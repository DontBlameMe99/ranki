//! Deck list screen: deck dialogs, header, summary, rows and the
//! virtualized table.

use super::{
    EPS, Fixture, Rt, STEP, assert_bar_shows, assert_menu_rows, assert_near,
    by_key, click_key, click_label, contains, counting_seed, near, no_save,
    press, row_count, runtime, runtime_at, scroll_bar, seed, start_review,
    style, text, text_in,
};
use crate::theme::Space;
use crate::{
    Options, ThemeChoice,
    app::{Launch, State, UiAction, View, dispatch, start_startup_load},
    components::SCROLL_BAR_GAP,
    decks, review, theme,
};
use ranki_model::{CardQueue, CardType, NewNote, StockModelKind, Store};
use rune::{Color, ElementInfo, FileHandle, Key, KeyEvent, Mods};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn text_element(rt: &Rt, value: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|element| {
            !element.exiting
                && element.role == "text"
                && element.text.as_deref() == Some(value)
        })
        .unwrap_or_else(|| panic!("no text element {value:?}"))
}

fn count_in(rt: &Rt, row: &ElementInfo, value: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|element| {
            !element.exiting
                && element.role == "text"
                && element.text.as_deref() == Some(value)
                && element
                    .text_style
                    .as_ref()
                    .is_some_and(|style| near(style.size, 15.0))
                && contains(row.rect, element.rect)
        })
        .unwrap_or_else(|| panic!("no count {value:?} in {:?}", row.key))
}

/// Any Study control drawn inside a deck row.
fn row_study_button(rt: &Rt, row: &ElementInfo) -> Option<ElementInfo> {
    rt.elements().into_iter().find(|element| {
        element
            .key
            .as_deref()
            .is_some_and(|key| key.starts_with("decks-study-"))
            && contains(row.rect, element.rect)
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "one assertion helper reports the four parts of a text style"
)]
fn assert_type(element: &ElementInfo, size: f32, weight: f32, what: &str) {
    let resolved = style(element);
    assert!(
        near(resolved.size, size),
        "{what} size: expected {size}, got {}",
        resolved.size
    );
    assert!(
        near(resolved.weight, weight),
        "{what} weight: expected {weight}, got {}",
        resolved.weight
    );
}

fn assert_tracking(element: &ElementInfo, tracking: f32, what: &str) {
    assert!(
        near(style(element).tracking, tracking),
        "{what} tracking: expected {tracking}, got {}",
        style(element).tracking
    );
}

fn decks_fixture() -> Result<Fixture, String> {
    let mut f = seed(1, no_save())?;
    f.rt.state
        .store
        .create_deck("Parent::Child")
        .map_err(|error| error.to_string())?;

    let seeded =
        f.rt.state
            .store
            .card(f.cards[0])
            .map_err(|error| error.to_string())?
            .ok_or("no seeded card")?;
    let mut review = seeded;
    review.card_type = CardType::Review;
    review.queue = CardQueue::Review;
    review.due = 0;
    review.interval = 1;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_secs()
        .try_into()
        .map_err(|_| "current time does not fit in i64")?;
    f.rt.state
        .store
        .update_card(&review, now)
        .map_err(|error| error.to_string())?;

    f.rt.update(|state, _| {
        state.options.theme = ThemeChoice::Dark;
        state.expanded.insert("Parent".to_owned());
        state.reload_collection();
        decks::refresh(state);
    });
    f.rt.frame(0.05);
    // The table now arrives with the first frame, so the review count's ink
    // springs from the zero colour it was drawn in; let the spring land.
    f.rt.frame(STEP);
    Ok(f)
}

fn large_decks_fixture() -> Result<Fixture, String> {
    let mut f = seed(0, no_save())?;
    for index in 0..400 {
        let _ =
            f.rt.state
                .store
                .create_deck(&format!("Aaa {index:04}"))
                .map_err(|error| error.to_string())?;
    }
    for index in 0..10 {
        let _ =
            f.rt.state
                .store
                .create_deck(&format!("000 Parent::Child {index:02}"))
                .map_err(|error| error.to_string())?;
    }
    let _ =
        f.rt.state
            .store
            .create_deck("Zzz Parent")
            .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| {
        state.reload_collection();
        decks::refresh(state);
    });
    f.rt.frame(STEP);
    Ok(f)
}

#[test]
fn grading_invalidates_deck_stats_until_decks_is_shown() -> Result<(), String> {
    let (mut f, calls, _) = counting_seed(4)?;
    start_review(&mut f);
    let totals = calls.totals();
    let forecast = calls.forecast();
    assert!(!f.rt.state.decks_ui.stale);

    press(&mut f.rt, Key::Text(" ".into()), Mods::default());
    press(&mut f.rt, Key::Text("3".into()), Mods::default());
    assert_eq!(f.rt.state.review.answered, 1);
    assert!(f.rt.state.decks_ui.stale);
    assert_eq!(calls.totals(), totals, "grading recomputed deck stats");
    assert_eq!(
        calls.forecast(),
        forecast,
        "grading recomputed the forecast"
    );

    f.rt.update(|state, tx| state.goto(View::Decks, tx));
    f.rt.frame(0.05);
    assert_eq!(calls.totals(), totals + 1);
    assert_eq!(calls.forecast(), forecast + 1);
    assert!(!f.rt.state.decks_ui.stale);
    Ok(())
}

#[test]
fn returning_to_decks_after_midnight_refreshes_counts() -> Result<(), String> {
    let (mut f, calls, _) = counting_seed(1)?;
    f.rt.frame(0.05);
    let totals = calls.totals();
    f.rt.state.decks_ui.today -= 1;

    f.rt.update(|state, tx| state.goto(View::Review, tx));
    f.rt.frame(0.05);
    f.rt.update(|state, tx| state.goto(View::Decks, tx));
    f.rt.frame(0.05);

    assert_eq!(calls.totals(), totals + 1);
    assert_ne!(f.rt.state.decks_ui.today, -1);
    Ok(())
}

#[test]
fn returning_to_a_fresh_decks_screen_keeps_its_counts() -> Result<(), String> {
    let (mut f, calls, _) = counting_seed(1)?;
    f.rt.frame(0.05);
    let totals = calls.totals();
    assert!(!f.rt.state.decks_ui.stale);
    f.rt.update(|state, tx| state.goto(View::Review, tx));
    f.rt.frame(0.05);
    f.rt.update(|state, tx| state.goto(View::Decks, tx));
    f.rt.frame(0.05);
    assert_eq!(calls.totals(), totals);
    assert!(!f.rt.state.decks_ui.stale);
    Ok(())
}

#[test]
fn creating_renaming_and_removing_a_deck_through_dialogs() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    click_key(&mut f.rt, "decks-create-button")?;
    assert!(f.rt.state.decks_ui.create_open);
    click_label(&mut f.rt, "Deck name")?;
    text(&mut f.rt, "Fresh");
    assert_eq!(f.rt.state.decks_ui.create_edit.text, "Fresh");
    click_key(&mut f.rt, "decks-create-submit")?;
    assert!(!f.rt.state.decks_ui.create_open);
    f.rt.frame(0.5);
    let decks = f.rt.state.store.decks().map_err(|e| e.to_string())?;
    let fresh = decks
        .iter()
        .find(|deck| deck.name == "Fresh")
        .ok_or("created deck missing from store")?;
    let fresh_id = fresh.id;
    assert!(f.rt.find("deck-row-Fresh").is_some());

    click_key(&mut f.rt, &format!("decks-menu-{fresh_id}-trigger"))?;
    click_label(&mut f.rt, "Rename")?;
    assert_eq!(f.rt.state.decks_ui.rename, Some(fresh_id));
    click_label(&mut f.rt, "Deck name")?;
    for _ in 0..f.rt.state.decks_ui.rename_edit.text.len() {
        press(&mut f.rt, Key::Backspace, Mods::default());
    }
    text(&mut f.rt, "Renamed");
    click_key(&mut f.rt, "decks-rename-submit")?;
    f.rt.frame(0.5);
    let decks = f.rt.state.store.decks().map_err(|e| e.to_string())?;
    assert!(decks.iter().any(|deck| deck.name == "Renamed"));
    assert!(f.rt.find("deck-row-Renamed").is_some());

    click_key(&mut f.rt, &format!("decks-menu-{fresh_id}-trigger"))?;
    click_label(&mut f.rt, "Remove")?;
    assert!(f.rt.state.confirmation.is_some());
    click_key(&mut f.rt, "confirm-primary")?;
    let decks = f.rt.state.store.decks().map_err(|e| e.to_string())?;
    assert!(!decks.iter().any(|deck| deck.id == fresh_id));
    assert!(f.rt.find("deck-row-Renamed").is_none());
    Ok(())
}

#[test]
fn importing_a_deck_announces_nothing_until_a_package_is_picked()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    click_key(&mut f.rt, "decks-import")?;
    assert!(f.rt.file_dialog().is_some(), "the press opens the picker");
    assert!(
        f.rt.state.toasts.is_empty(),
        "no toast while the picker is open: {:?}",
        f.rt.state
            .toasts
            .iter()
            .map(|toast| &toast.text)
            .collect::<Vec<_>>()
    );
    f.rt.resolve_file_dialog_handle(None)
        .map_err(|error| error.to_string())?;
    f.rt.frame(0.05);
    assert!(
        f.rt.state.toasts.is_empty(),
        "cancelling the picker stays quiet"
    );
    Ok(())
}

#[test]
fn the_remove_dialog_keeps_its_buttons_off_the_panel_edge() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    let deck = f.deck;
    click_key(&mut f.rt, &format!("decks-menu-{deck}-trigger"))?;
    click_label(&mut f.rt, "Remove")?;
    let panel = by_key(&f.rt, "confirm-dialog").rect;
    let inset = Space::SECTION.px();
    let accept = by_key(&f.rt, "confirm-primary").rect;
    assert!(
        accept[0] >= panel[0] + inset - EPS
            && accept[0] + accept[2] <= panel[0] + panel[2] - inset + EPS
            && accept[1] + accept[3] <= panel[1] + panel[3] - inset + EPS,
        "the accept button sits on the dialog's edge: {accept:?} in {panel:?}"
    );
    Ok(())
}

#[test]
fn a_right_click_opens_the_menu_without_lighting_the_three_dot_button()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let colors = f.rt.state.colors();
    let lit = theme::alpha(colors.mauve, 0.16);
    let deck = f.deck;
    let trigger = format!("decks-menu-{deck}-trigger");
    let row = by_key(&f.rt, "deck-row-Seeded").rect;
    let (x, y) = (row[0] + 120.0, row[1] + row[3] * 0.5);

    f.rt.secondary_down(x, y);
    f.rt.secondary_up(x, y);
    f.rt.frame(STEP);
    assert!(f.rt.state.decks_ui.menu.is_some(), "the row opens the menu");
    assert_ne!(
        by_key(&f.rt, &trigger).fill,
        lit,
        "a right click leaves the three-dot button unlit"
    );

    click_key(&mut f.rt, "decks-search")?;
    assert!(
        f.rt.state.decks_ui.menu.is_none(),
        "a press outside the menu closes it"
    );

    click_key(&mut f.rt, &trigger)?;
    assert_eq!(
        by_key(&f.rt, &trigger).fill,
        lit,
        "the pressed button holds its open shade"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one test walks the header and summary in layout order"
)]
fn decks_header_and_summary_match_the_redesign() -> Result<(), String> {
    let f = decks_fixture()?;
    let colors = f.rt.state.colors();

    let title =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element.role == "text"
                    && element.text.as_deref() == Some("Decks")
                    && element
                        .text_style
                        .as_ref()
                        .is_some_and(|style| near(style.size, 28.0))
            })
            .ok_or("no Decks header title")?;
    assert_type(&title, 28.0, 700.0, "header title");
    assert_tracking(&title, -0.28, "header title");

    // The page leads with one filled action. The quiet ones beside it keep no
    // box until the pointer reaches them.
    let create = by_key(&f.rt, "decks-create-button");
    assert_near(create.rect[3], 44.0, "decks-create-button height");
    assert_near(create.radius, 12.0, "decks-create-button radius");
    assert_eq!(create.fill, colors.mauve, "decks-create-button fill");
    assert_eq!(
        create.border_color.map_or(0.0, |edge| edge.a),
        0.0,
        "decks-create-button draws no painted rim"
    );
    assert_type(
        &text_in(&f.rt, "Create deck", &create),
        14.0,
        600.0,
        "create",
    );
    for (key, label) in [
        ("decks-import", "Import deck"),
        ("decks-filtered-button", "Filtered deck"),
    ] {
        let button = by_key(&f.rt, key);
        assert_near(button.rect[3], 44.0, &format!("{key} height"));
        assert_near(button.radius, 12.0, &format!("{key} radius"));
        assert_eq!(button.fill.hex(), "#00000000", "{key} fill");
        assert_eq!(
            button.border_color.map_or(0.0, |edge| edge.a),
            0.0,
            "{key} draws no painted rim"
        );
        assert_type(&text_in(&f.rt, label, &button), 14.0, 500.0, label);
    }

    // The one search bar: its shell carries the inset, and its field sits at
    // the shell's own edge.
    let shell = by_key(&f.rt, "decks-search");
    assert!(
        near(shell.inset[0], 12.0),
        "search shell left inset: {:?}",
        shell.inset
    );
    let field = by_key(&f.rt, "decks-search-input");
    assert!(
        near(field.inset[2], 0.0),
        "search field right inset: {:?}",
        field.inset
    );

    let study_all = by_key(&f.rt, "decks-study-all");
    assert_near(study_all.rect[3], 56.0, "study all height");
    assert_near(
        study_all.radius,
        theme::Rounding::Pill.px(),
        "study all radius",
    );
    let capsule = study_all.radius.min(study_all.rect[3] * 0.5);
    assert_near(capsule, 28.0, "study all capsule");
    assert_eq!(study_all.fill, colors.mauve, "study all fill");
    assert_type(
        &text_in(&f.rt, "Study", &study_all),
        16.0,
        600.0,
        "Study label",
    );

    assert_type(&text_element(&f.rt, "Due today"), 15.0, 400.0, "due label");
    let totals = f.rt.state.decks_ui.totals;
    let due = totals.new_cards + totals.learning_cards + totals.review_cards;
    let due_text = due.to_string();
    let big =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element.role == "text"
                    && element.text.as_deref() == Some(due_text.as_str())
                    && element
                        .text_style
                        .as_ref()
                        .is_some_and(|style| near(style.size, 72.0))
            })
            .ok_or("no big due count")?;
    assert_type(&big, 72.0, 700.0, "big due count");
    assert!(
        near(style(&big).line_height, 72.0),
        "big due count line height: expected 72, got {}",
        style(&big).line_height
    );
    assert_near(
        study_all.rect[1] + study_all.rect[3] / 2.0,
        big.rect[1] + big.rect[3] / 2.0,
        "study all center against the big due count",
    );

    assert_type(
        &text_element(&f.rt, "Next 7 days"),
        18.0,
        600.0,
        "forecast title",
    );
    let pill_text =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element
                    .text
                    .as_deref()
                    .is_some_and(|text| text.ends_with(" due"))
            })
            .ok_or("no forecast pill text")?;
    assert_type(&pill_text, 13.0, 600.0, "forecast pill");
    let pill =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                near(element.radius, 12.0)
                    && element.fill == colors.surface0
                    && contains(element.rect, pill_text.rect)
            })
            .ok_or("no forecast pill")?;
    assert_near(pill.radius, 12.0, "forecast pill radius");
    assert_eq!(pill.fill, colors.surface0, "forecast pill fill");
    Ok(())
}

#[test]
fn deck_rows_explain_their_card_counts() -> Result<(), String> {
    let f = decks_fixture()?;
    let root = by_key(&f.rt, "deck-row-Seeded");
    let mut counted: Vec<(f32, String)> = f
        .rt
        .elements()
        .into_iter()
        .filter(|element| !element.exiting && contains(root.rect, element.rect))
        .filter_map(|element| {
            let help = element.help?;
            help.contains("in its subdecks")
                .then_some((element.rect[0], help))
        })
        .collect();
    counted.sort_by(|left, right| left.0.total_cmp(&right.0));
    for (help, wanted) in counted.iter().zip([
        "New cards here and in its subdecks, not answered yet.",
        "Learning cards here and in its subdecks, back within minutes.",
        "Review cards here and in its subdecks, back in days or months.",
    ]) {
        assert_eq!(help.1, wanted, "the cells explain themselves in order");
    }
    assert_eq!(counted.len(), 3, "one tooltip a column: {counted:?}");
    Ok(())
}

#[test]
fn decks_table_and_rows_match_the_redesign() -> Result<(), String> {
    let f = decks_fixture()?;
    let colors = f.rt.state.colors();

    let table = by_key(&f.rt, "decks-table");
    assert_eq!(table.fill, colors.surface0, "table frame fill");
    assert_near(table.radius, 20.0, "table radius");

    let body =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element.fill == colors.base
                    && near(element.radius, 20.0)
                    && contains(table.rect, element.rect)
            })
            .ok_or("no table body")?;
    let insets = [
        body.rect[0] - table.rect[0],
        body.rect[1] - table.rect[1],
        (table.rect[0] + table.rect[2]) - (body.rect[0] + body.rect[2]),
        (table.rect[1] + table.rect[3]) - (body.rect[1] + body.rect[3]),
    ];
    for inset in insets {
        assert_near(inset, Space::INLINE.px(), "table body inset");
    }

    let new_header = text_element(&f.rt, "NEW");
    assert_tracking(&new_header, 0.72, "NEW header");
    let header =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element.fill == colors.crust
                    && near(element.rect[3], 48.0)
                    && contains(element.rect, new_header.rect)
            })
            .ok_or("no table header row")?;
    assert_eq!(header.fill, colors.crust, "header row fill");
    assert_near(header.rect[3], 48.0, "header row height");

    let root = by_key(&f.rt, "deck-row-Seeded");
    assert_near(root.rect[3], 68.0, "root row height");
    let tile =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                near(element.rect[2], 36.0)
                    && near(element.rect[3], 36.0)
                    && near(element.radius, 12.0)
                    && contains(root.rect, element.rect)
            })
            .ok_or("no root deck tile")?;
    assert_near(tile.rect[2], 36.0, "root tile width");
    assert_near(tile.rect[3], 36.0, "root tile height");
    assert_near(tile.radius, 12.0, "root tile radius");

    assert!(
        row_study_button(&f.rt, &root).is_none(),
        "deck rows carry no Study button"
    );

    let menu =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element.key.as_deref().is_some_and(|key| {
                    key.starts_with("decks-menu-") && key.ends_with("-trigger")
                }) && contains(root.rect, element.rect)
            })
            .ok_or("no root deck menu trigger")?;
    assert_near(menu.rect[2], 44.0, "menu trigger width");
    assert_near(menu.rect[3], 44.0, "menu trigger height");
    assert_near(menu.radius, 12.0, "menu trigger radius");
    let dots = text_in(&f.rt, "•••", &menu);
    assert_eq!(dots.text.as_deref(), Some("•••"));
    assert_type(&dots, 11.0, 400.0, "menu dots");
    assert_tracking(&dots, 2.0, "menu dots");

    let child = by_key(&f.rt, "deck-row-Parent::Child");
    assert_near(child.rect[3], 56.0, "child row height");
    assert_eq!(child.fill, colors.mantle, "child row fill");

    let parent = by_key(&f.rt, "deck-row-Parent");
    assert!(f.rt.state.expanded.contains("Parent"));
    assert_eq!(parent.fill, colors.surface0, "expanded parent row fill");
    Ok(())
}

#[test]
fn a_studied_deck_row_is_not_marked() -> Result<(), String> {
    let mut f = decks_fixture()?;
    let colors = f.rt.state.colors();
    let deck = f.deck;
    start_review(&mut f);
    press(&mut f.rt, Key::Escape, Mods::default());
    assert_eq!(
        f.rt.state.selected,
        Some(deck),
        "the studied deck stays current"
    );

    let row = by_key(&f.rt, "deck-row-Seeded");
    assert_eq!(row.fill, colors.base, "a studied row keeps the plain fill");
    let marked = f.rt.elements().into_iter().any(|element| {
        element.fill == colors.mauve
            && near(element.rect[2], 2.0)
            && contains(row.rect, element.rect)
    });
    assert!(!marked, "no accent line marks the studied row");
    Ok(())
}

/// Whether the container paints a deck's color tile: a tinted square in `hue`.
fn paints_deck_tile(rt: &Rt, container: &ElementInfo, hue: Color) -> bool {
    deck_tile(rt, container, hue).is_some()
}

/// The deck's color tile inside a row: a tinted square in `hue`.
fn deck_tile(
    rt: &Rt,
    container: &ElementInfo,
    hue: Color,
) -> Option<ElementInfo> {
    rt.elements().into_iter().find(|element| {
        !element.exiting
            && near(element.rect[2], element.rect[3])
            && element.rect[2] >= 24.0
            && element.fill == theme::alpha(hue, 0.16)
            && contains(container.rect, element.rect)
    })
}

#[test]
fn a_deck_keeps_one_color_on_every_screen() -> Result<(), String> {
    let mut f = decks_fixture()?;
    let colors = f.rt.state.colors();
    let parent_hue = theme::deck_hue("Parent", colors);
    let child_hue = theme::deck_hue("Parent::Child", colors);
    assert_ne!(parent_hue, child_hue, "a subdeck takes its own hue");

    let model =
        f.rt.state
            .store
            .ensure_model(StockModelKind::Basic)
            .map_err(|error| error.to_string())?;
    let child =
        f.rt.state
            .decks
            .iter()
            .find(|deck| deck.name == "Parent::Child")
            .map(|deck| deck.id)
            .ok_or("no child deck")?;
    let note = NewNote {
        model_id: model.id,
        deck_id: child,
        fields: vec![String::from("Where?"), String::from("Here")],
        tags: Vec::new(),
    };
    let _ =
        f.rt.state
            .store
            .add_note(&note)
            .map_err(|error| error.to_string())?;

    f.rt.update(|state, _| state.reload_collection());
    let parent = by_key(&f.rt, "deck-row-Parent");
    assert!(
        paints_deck_tile(&f.rt, &parent, parent_hue),
        "the deck table paints the row's tile in the deck's hue"
    );

    f.rt.update(|state, tx| state.goto(View::Browse, tx));
    f.rt.frame(STEP);
    let group = by_key(&f.rt, "browse-group-Parent");
    assert!(
        paints_deck_tile(&f.rt, &group, parent_hue),
        "the browser paints the deck in the hue the table gave it"
    );
    click_key(&mut f.rt, "browse-group-Parent")?;
    f.rt.frame(STEP);
    let subdeck = by_key(&f.rt, "browse-group-Parent::Child");
    assert!(
        paints_deck_tile(&f.rt, &subdeck, child_hue),
        "the browser gives the subdeck its own hue"
    );

    f.rt.update(|state, tx| state.goto(View::AddCard, tx));
    f.rt.frame(STEP);
    f.rt.update(|state, _| state.add.deck_id = Some(child));
    f.rt.frame(STEP);
    let button = by_key(&f.rt, "add-deck-picker");
    assert!(
        paints_deck_tile(&f.rt, &button, child_hue),
        "the add form paints the chosen deck in its hue"
    );

    click_key(&mut f.rt, "add-deck-picker")?;
    f.rt.frame(STEP);
    let index =
        f.rt.state
            .decks
            .iter()
            .position(|deck| deck.id == child)
            .ok_or("the child deck left the list")?;
    let row = by_key(&f.rt, &format!("add-deck-{index}"));
    let tinted = f.rt.elements().into_iter().any(|element| {
        !element.exiting
            && element.role == "icon"
            && element.text_color == Some(child_hue)
            && contains(row.rect, element.rect)
    });
    assert!(tinted, "the picker paints the deck's row in its hue");
    Ok(())
}

#[test]
fn a_subdeck_row_paints_its_own_tile() -> Result<(), String> {
    let mut f = decks_fixture()?;
    let colors = f.rt.state.colors();
    for path in ["Parent::Child::Grand", "Parent::Sibling"] {
        f.rt.state
            .store
            .create_deck(path)
            .map_err(|error| error.to_string())?;
    }
    f.rt.update(|state, _| {
        let _ = state.expanded.insert("Parent::Child".to_owned());
        state.reload_collection();
        decks::refresh(state);
    });
    f.rt.frame(STEP);

    for path in ["Parent::Child", "Parent::Child::Grand", "Parent::Sibling"] {
        let row = by_key(&f.rt, &format!("deck-row-{path}"));
        assert!(
            paints_deck_tile(&f.rt, &row, theme::deck_hue(path, colors)),
            "the {path} row paints its own tile"
        );
    }
    let tile = |path: &str| {
        let row = by_key(&f.rt, &format!("deck-row-{path}"));
        deck_tile(&f.rt, &row, theme::deck_hue(path, colors))
            .unwrap_or_else(|| panic!("no tile on the {path} row"))
            .rect[0]
    };
    assert_near(
        tile("Parent::Sibling"),
        tile("Parent::Child"),
        "a childless subdeck's tile lines up with its siblings' tiles",
    );
    Ok(())
}

/// Moves the fixture's cards into future review days.
fn schedule_ahead(f: &mut Fixture, days: &[i64]) -> Result<(), String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())
        .map(|elapsed| i64::try_from(elapsed.as_secs()).unwrap_or_default())?;
    let ids = f.cards.clone();
    let store = f.rt.state.store.as_mut();
    let today = i64::from(
        store
            .timing(now)
            .map_err(|error| error.to_string())?
            .days_elapsed,
    );
    for (id, day) in ids.iter().zip(days) {
        let mut card = store
            .card(*id)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("no card {id}"))?;
        card.card_type = CardType::Review;
        card.queue = CardQueue::Review;
        card.due = today.saturating_add(*day);
        card.interval = 12;
        store
            .update_card(&card, now)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[test]
fn a_deck_with_nothing_due_offers_study_ahead() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    schedule_ahead(&mut f, &[1, 1, 4])?;
    decks::refresh(&mut f.rt.state);
    f.rt.frame(STEP);

    click_key(&mut f.rt, "deck-row-Seeded")?;

    assert_eq!(f.rt.state.view, View::Review, "the session still opens");
    assert_eq!(
        f.rt.state.review.study_ahead,
        Some(f.deck),
        "the caught-up panel offers the deck"
    );
    assert!(
        !f.rt.state.study_ahead.is_open(),
        "nothing opens until the offer is pressed"
    );
    assert!(
        f.rt.elements().into_iter().any(|element| {
            !element.exiting
                && element.role == "text"
                && element.text.as_deref() == Some("All caught up")
        }),
        "the caught-up panel shows"
    );

    click_key(&mut f.rt, "caught-up-study-ahead")?;

    assert!(
        f.rt.state.study_ahead.is_open(),
        "the offer opens the dialog"
    );
    let tomorrow = by_key(&f.rt, "study-ahead-day-1");
    text_in(&f.rt, "2", &tomorrow);
    text_in(&f.rt, "+1d", &tomorrow);
    let later = by_key(&f.rt, "study-ahead-day-4");
    text_in(&f.rt, "1", &later);
    text_in(&f.rt, "+4d", &later);
    let zero = by_key(&f.rt, "study-ahead-day-2");
    text_in(&f.rt, "0", &zero);
    Ok(())
}

/// The panel behind the buttons paints `surface0`, so the one button carrying
/// the accent needs a fill that marks it as a control, and the offer hangs
/// clear of the title above it.
#[test]
fn the_caught_up_panel_paints_one_fill_that_clears_3_to_1() -> Result<(), String>
{
    for appearance in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut f = seed(3, no_save())?;
        f.rt.update(|state, _| state.options.theme = appearance);
        schedule_ahead(&mut f, &[1, 1, 4])?;
        decks::refresh(&mut f.rt.state);
        f.rt.frame(STEP);

        click_key(&mut f.rt, "deck-row-Seeded")?;

        let offer = by_key(&f.rt, "caught-up-study-ahead");
        assert_panel_fill(&f.rt, &offer, appearance);
        let title = text_element(&f.rt, "All caught up");
        let above = offer.rect[1] - (title.rect[1] + title.rect[3]);
        assert_near(
            above,
            Space::BLOCK.px() + Space::GROUP.px(),
            "room above the offer",
        );

        // Study with nothing due has no deck to gather into, so the panel
        // offers nothing and the exit keeps the accent.
        let mut f = seed(2, no_save())?;
        f.rt.update(|state, _| state.options.theme = appearance);
        schedule_ahead(&mut f, &[3, 5])?;
        f.rt.update(|state, tx| review::start(state, None, tx));
        f.rt.frame(STEP);
        assert_panel_fill(
            &f.rt,
            &by_key(&f.rt, "summary-Back to decks"),
            appearance,
        );
    }
    Ok(())
}

/// A button on the caught-up panel clears 3:1 against what is painted behind it.
fn assert_panel_fill(rt: &Rt, button: &ElementInfo, appearance: ThemeChoice) {
    let ratio = theme::contrast(button.fill, backdrop(rt, button));
    assert!(
        ratio >= 3.0,
        "{appearance:?} {:?} fill is {ratio:.2}:1 against the panel",
        button.key
    );
}

/// The fill painted directly behind an element.
fn backdrop(rt: &Rt, element: &ElementInfo) -> Color {
    let elements = rt.elements();
    let mut path = element.path.clone();
    while let Some(index) = path.rfind('/') {
        path.truncate(index);
        if let Some(painted) = elements
            .iter()
            .find(|other| other.path == path && other.fill.a > 0.5)
        {
            return painted.fill;
        }
    }
    panic!("no painted backdrop behind {:?}", element.key);
}

#[test]
fn studying_every_deck_offers_no_study_ahead() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    schedule_ahead(&mut f, &[3, 5])?;
    f.rt.update(|state, tx| review::start(state, None, tx));
    f.rt.frame(STEP);

    assert_eq!(f.rt.state.view, View::Review);
    assert_eq!(
        f.rt.state.review.study_ahead, None,
        "every-deck scope has no deck to gather into"
    );
    assert!(
        !f.rt.elements().into_iter().any(|element| {
            !element.exiting
                && element.key.as_deref() == Some("caught-up-study-ahead")
        }),
        "no offer is drawn"
    );
    Ok(())
}

#[test]
fn study_ahead_only_offers_cards_the_days_cover() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    schedule_ahead(&mut f, &[12, 40])?;
    decks::refresh(&mut f.rt.state);
    f.rt.frame(STEP);

    click_key(&mut f.rt, "deck-row-Seeded")?;
    click_key(&mut f.rt, "caught-up-study-ahead")?;

    assert!(
        f.rt.state.study_ahead.is_open(),
        "the offer opens the dialog"
    );
    assert!(
        f.rt.elements().into_iter().any(|element| {
            !element.exiting
                && element.role == "text"
                && element.text.as_deref()
                    == Some("Nothing matches in those days")
        }),
        "a week of nothing reads as nothing"
    );
    Ok(())
}

#[test]
fn study_ahead_gathers_the_cards_and_opens_the_session() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    schedule_ahead(&mut f, &[1, 1, 4])?;
    decks::refresh(&mut f.rt.state);
    f.rt.frame(STEP);

    click_key(&mut f.rt, "deck-row-Seeded")?;
    click_key(&mut f.rt, "caught-up-study-ahead")?;
    click_key(&mut f.rt, "study-ahead-start")?;

    assert!(
        !f.rt.state.study_ahead.is_open(),
        "confirming closes the dialog"
    );
    assert_eq!(f.rt.state.view, View::Review, "the session opens");
    let ahead =
        f.rt.state
            .decks
            .iter()
            .find(|deck| deck.name == "Study ahead: Seeded")
            .map(|deck| deck.id)
            .ok_or("no study ahead deck")?;
    assert_eq!(f.rt.state.selected, Some(ahead));
    let gathered =
        f.rt.state
            .store
            .find_cards("deck:\"Study ahead: Seeded\"")
            .map_err(|error| error.to_string())?;
    assert_eq!(gathered.len(), 3, "every matching card moved");
    let home =
        f.rt.state
            .store
            .find_cards("deck:Seeded")
            .map_err(|error| error.to_string())?;
    assert!(home.is_empty(), "the home deck lent them out");
    assert!(f.rt.state.review.current.is_some(), "a card is on stage");
    Ok(())
}

#[test]
fn a_second_study_ahead_refills_the_deck_it_made() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    schedule_ahead(&mut f, &[1, 2, 3])?;
    decks::refresh(&mut f.rt.state);
    f.rt.frame(STEP);
    click_key(&mut f.rt, "deck-row-Seeded")?;
    click_key(&mut f.rt, "caught-up-study-ahead")?;
    click_key(&mut f.rt, "study-ahead-start")?;
    let ahead =
        f.rt.state
            .decks
            .iter()
            .find(|deck| deck.name == "Study ahead: Seeded")
            .map(|deck| deck.id)
            .ok_or("no study ahead deck")?;
    f.rt.state
        .store
        .empty_filtered_deck(ahead)
        .map_err(|error| error.to_string())?;
    f.rt.state.reload_collection();
    decks::refresh(&mut f.rt.state);
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenDecks, tx));
    f.rt.frame(STEP);

    click_key(&mut f.rt, "deck-row-Seeded")?;
    click_key(&mut f.rt, "caught-up-study-ahead")?;
    assert!(
        f.rt.state.study_ahead.is_open(),
        "the empty collection offers it again"
    );
    click_key(&mut f.rt, "study-ahead-start")?;

    assert!(!f.rt.state.study_ahead.is_open(), "no name clash");
    let named =
        f.rt.state
            .decks
            .iter()
            .filter(|deck| deck.name == "Study ahead: Seeded")
            .count();
    assert_eq!(named, 1, "the same deck is reused");
    assert_eq!(f.rt.state.view, View::Review);
    Ok(())
}

#[test]
fn pressing_a_deck_row_starts_its_review() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, "deck-row-Seeded")?;
    assert_eq!(f.rt.state.view, View::Review, "row press opens the review");
    assert_eq!(f.rt.state.selected, Some(f.deck));
    Ok(())
}

#[test]
fn space_starts_studying_every_deck() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.view, View::Decks, "the decks screen is open");

    press(&mut f.rt, Key::Text(String::from(" ")), Mods::default());

    assert_eq!(f.rt.state.view, View::Review, "space opens the session");
    assert!(f.rt.state.review.scope_all, "space studies every deck");
    Ok(())
}

#[test]
fn space_in_the_search_field_stays_in_the_query() -> Result<(), String> {
    let mut f = seed(2, no_save())?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, "decks-search")?;

    press(&mut f.rt, Key::Text(String::from(" ")), Mods::default());

    assert_eq!(f.rt.state.view, View::Decks, "the search keeps the space");
    assert_eq!(f.rt.state.decks_ui.search.text, " ");
    Ok(())
}

#[test]
fn space_just_after_the_summary_does_not_reopen_a_session() -> Result<(), String>
{
    let mut f = seed(1, no_save())?;
    f.rt.frame(STEP);
    press(&mut f.rt, Key::Text(String::from(" ")), Mods::default());
    press(&mut f.rt, Key::Text(String::from(" ")), Mods::default());
    press(&mut f.rt, Key::Text(String::from("4")), Mods::default());
    press(&mut f.rt, Key::Text(String::from(" ")), Mods::default());
    assert_eq!(f.rt.state.view, View::Decks, "the summary closes on decks");

    f.rt.key(KeyEvent {
        key: Key::Text(String::from(" ")),
        mods: Mods::default(),
    });
    f.rt.frame(0.05);

    assert_eq!(
        f.rt.state.view,
        View::Decks,
        "the press that ended the session does not reopen it"
    );

    f.rt.frame(STEP);
    press(&mut f.rt, Key::Text(String::from(" ")), Mods::default());
    assert_eq!(
        f.rt.state.view,
        View::Review,
        "a later press opens the study screen again"
    );
    Ok(())
}

#[test]
fn deck_count_cells_track_due_state() -> Result<(), String> {
    let f = decks_fixture()?;
    let colors = f.rt.state.colors();

    let positive = count_in(&f.rt, &by_key(&f.rt, "deck-row-Seeded"), "1");
    assert_type(&positive, 15.0, 700.0, "positive review count");
    assert_eq!(
        positive.text_color,
        Some(colors.green),
        "positive count ink"
    );

    let zero = count_in(&f.rt, &by_key(&f.rt, "deck-row-Parent::Child"), "0");
    assert_type(&zero, 15.0, 600.0, "zero count");
    assert_eq!(zero.text_color, Some(colors.overlay), "zero count ink");
    Ok(())
}

fn decks_fixture_with_long_nested_deck() -> Result<Fixture, String> {
    let mut f = decks_fixture()?;
    let long_deck =
        f.rt.state
            .store
            .create_deck("Parent::this_is_a_very_long_nested_deck_name")
            .map_err(|error| error.to_string())?;
    let mut card =
        f.rt.state
            .store
            .card(f.cards[0])
            .map_err(|error| error.to_string())?
            .ok_or("no seeded card")?;
    card.deck_id = long_deck.id;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_secs()
        .try_into()
        .map_err(|_| "current time does not fit in i64")?;
    f.rt.state
        .store
        .update_card(&card, now)
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| {
        state.reload_collection();
        decks::refresh(state);
    });
    Ok(f)
}

#[test]
fn decks_search_width_follows_the_breakpoint() -> Result<(), String> {
    let page_x = 2.0 * theme::page_padding(true).0.px();
    for (viewport, expected) in [
        ((390.0, 844.0), 390.0 - page_x),
        ((600.0, 800.0), 600.0 - page_x),
        ((639.0, 800.0), 639.0 - page_x),
        ((640.0, 800.0), 320.0),
        ((834.0, 1112.0), 320.0),
        ((1280.0, 800.0), 320.0),
    ] {
        let f = decks_fixture()?;
        let mut rt = runtime_at(f.rt.state, viewport);
        rt.frame(0.05);

        let shell = by_key(&rt, "decks-search");
        assert_near(
            shell.rect[2],
            expected,
            &format!("search width at {viewport:?}"),
        );
    }
    Ok(())
}

#[test]
fn decks_phone_table_hides_queue_columns() -> Result<(), String> {
    let mut f = decks_fixture_with_long_nested_deck()?;
    let state = f.rt.state;
    f.rt = runtime_at(state, (390.0, 844.0));
    f.rt.frame(0.05);

    let table = by_key(&f.rt, "decks-table");
    let _ = text_in(&f.rt, "DECK", &table);
    let header_texts: Vec<String> =
        f.rt.elements()
            .into_iter()
            .filter(|element| {
                !element.exiting
                    && contains(table.rect, element.rect)
                    && element.role == "text"
            })
            .filter_map(|element| element.text)
            .collect();
    for label in ["NEW", "LEARNING", "REVIEW"] {
        assert!(
            !header_texts.iter().any(|text| text == label),
            "compact table shows {label} header"
        );
    }

    for row in f.rt.elements().into_iter().filter(|element| {
        !element.exiting
            && element
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("deck-row-"))
    }) {
        let texts: Vec<String> =
            f.rt.elements()
                .into_iter()
                .filter(|element| {
                    !element.exiting
                        && contains(row.rect, element.rect)
                        && element.role == "text"
                })
                .filter_map(|element| element.text)
                .collect();
        assert!(
            !texts.iter().any(|text| text == "0" || text == "1"),
            "compact card row {:?} shows queue counts: {texts:?}",
            row.key
        );
    }
    let row = by_key(
        &f.rt,
        "deck-row-Parent::this_is_a_very_long_nested_deck_name",
    );
    let menu =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element.key.as_deref().is_some_and(|key| {
                    key.starts_with("decks-menu-") && key.ends_with("-trigger")
                }) && contains(row.rect, element.rect)
            })
            .ok_or("no long nested deck menu trigger")?;
    let name =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                !element.exiting
                    && element.role == "text"
                    && element.text.as_deref().is_some_and(|text| {
                        text.starts_with("this_is_a_very_long")
                    })
            })
            .ok_or("no long nested deck label")?;
    // A phone row holds a touch-sized trigger, not the desktop action column.
    let actions_left = menu.rect[0] + menu.rect[2] - theme::MOBILE_TOUCH_TARGET;
    assert!(
        name.rect[0] + name.rect[2] <= actions_left + 1.0,
        "long nested name ends at {}, actions column starts at {}",
        name.rect[0] + name.rect[2],
        actions_left
    );
    Ok(())
}

/// A deck name wider than its row is cut with an ellipsis and keeps its whole
/// words on hover.
#[test]
fn a_long_deck_name_is_cut_and_keeps_its_whole_words() -> Result<(), String> {
    let mut f = decks_fixture_with_long_nested_deck()?;
    let state = f.rt.state;
    f.rt = runtime_at(state, (390.0, 844.0));
    f.rt.frame(0.05);

    let name =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                !element.exiting
                    && element.role == "text"
                    && element.text.as_deref().is_some_and(|text| {
                        text.starts_with("this_is_a_very_long")
                    })
            })
            .ok_or("no long nested deck label")?;
    assert!(name.truncate, "the name is cut, not wrapped");
    assert_eq!(
        name.help.as_deref(),
        name.text.as_deref(),
        "the cut name keeps its whole words on hover"
    );
    Ok(())
}

/// A text button says what it does in its own words, so resting on it opens no
/// tooltip. A glyph button has no words of its own, so it keeps one.
#[test]
fn a_text_button_answers_no_hover_and_a_glyph_button_does() -> Result<(), String>
{
    let mut f = decks_fixture()?;
    f.rt.frame(STEP);
    let create = by_key(&f.rt, "decks-create-button");
    assert_eq!(create.help, None, "the label is the whole story");
    f.rt.pointer_move(
        create.rect[0] + create.rect[2] * 0.5,
        create.rect[1] + create.rect[3] * 0.5,
    );
    for _ in 0..24 {
        f.rt.frame(1.0 / 60.0);
    }
    assert!(
        f.rt.help_tooltip().is_none(),
        "the resting label shows no tooltip: {:?}",
        f.rt.help_tooltip()
    );

    let menu = by_key(&f.rt, &format!("decks-menu-{}-trigger", f.deck));
    assert_eq!(menu.help.as_deref(), Some("Manage deck"));
    Ok(())
}

#[test]
fn decks_table_mounts_only_a_window_of_rows() -> Result<(), String> {
    let mut f = large_decks_fixture()?;
    let mounted = row_count(&f.rt, "deck-row-");
    assert!(mounted > 0 && mounted < 120, "mounted deck rows: {mounted}");
    assert!(f.rt.find("deck-row-000 Parent").is_some());
    assert!(f.rt.find("deck-row-Zzz Parent").is_none());

    f.rt.update(|_, tx| tx.scroll_to_bottom_instant("decks-scroll"));
    f.rt.frame(STEP);
    assert!(f.rt.find("deck-row-Zzz Parent").is_some());
    let mounted = row_count(&f.rt, "deck-row-");
    assert!(mounted < 120, "mounted deck rows at the end: {mounted}");
    Ok(())
}

#[test]
fn virtual_decks_search_keeps_deep_ancestors() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.state
        .store
        .create_deck("Parent::Child::Grand")
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| {
        state.reload_collection();
        decks::refresh(state);
    });
    f.rt.frame(STEP);
    click_key(&mut f.rt, "decks-search")?;
    text(&mut f.rt, "Grand");

    assert_eq!(row_count(&f.rt, "deck-row-"), 3);
    assert!(f.rt.find("deck-row-Parent").is_some());
    assert!(f.rt.find("deck-row-Parent::Child").is_some());
    assert!(f.rt.find("deck-row-Parent::Child::Grand").is_some());
    Ok(())
}

#[test]
fn virtual_decks_search_and_expansion_still_find_rows() -> Result<(), String> {
    let mut f = large_decks_fixture()?;
    click_key(&mut f.rt, "decks-search")?;
    text(&mut f.rt, "CHILD 09");
    assert_eq!(
        row_count(&f.rt, "deck-row-"),
        2,
        "search keeps its ancestor"
    );
    assert!(f.rt.find("deck-row-000 Parent").is_some());
    assert!(f.rt.find("deck-row-000 Parent::Child 09").is_some());

    f.rt.update(|state, _| {
        state.decks_ui.search.clear();
        state.decks_ui.invalidate();
    });
    f.rt.frame(STEP);
    assert!(f.rt.find("deck-row-000 Parent::Child 09").is_none());

    click_key(&mut f.rt, "decks-chevron-000 Parent")?;
    f.rt.frame(STEP);
    assert!(f.rt.find("deck-row-000 Parent::Child 09").is_some());
    Ok(())
}

#[test]
fn the_first_frame_shows_the_deck_rows() -> Result<(), String> {
    let f = seed(1, no_save())?;

    let row = by_key(&f.rt, "deck-row-Seeded");
    assert_near(row.rect[3], 68.0, "first-frame row height");
    let empty_panel = f.rt.elements().into_iter().any(|element| {
        !element.exiting
            && element.role == "text"
            && element.text.as_deref() == Some("No decks match")
    });
    assert!(!empty_panel, "the first frame painted the empty deck panel");
    Ok(())
}

#[test]
fn the_deck_table_keeps_the_page_bottom_at_the_end_of_the_scroll()
-> Result<(), String> {
    let mut f = seed(0, no_save())?;
    for index in 0..40 {
        let _ =
            f.rt.state
                .store
                .create_deck(&format!("Aaa {index:02}"))
                .map_err(|error| error.to_string())?;
    }
    f.rt.update(|state, _| {
        state.reload_collection();
        decks::refresh(state);
    });
    f.rt.frame(STEP);
    // Rows mount and measure as the table scrolls, so the viewport's end moves
    // under the scroll until it settles.
    let mut bottom = 0.0;
    for _ in 0..4 {
        f.rt.update(|_, tx| tx.scroll_to_bottom_instant("decks-scroll"));
        f.rt.frame(STEP);
        let table = by_key(&f.rt, "decks-table");
        let reached = table.rect[1] + table.rect[3];
        let settled = (reached - bottom).abs() < 0.5;
        bottom = reached;
        if settled {
            break;
        }
    }

    let (_, _, page_bottom) =
        theme::page_padding(theme::compact_content(f.rt.state.width));
    let end = f.rt.state.height - page_bottom.px();
    assert!(
        (bottom - end).abs() <= 1.0,
        "the table ends {bottom}, the page bottom {end}"
    );
    Ok(())
}

/// A window that opens before the collection is read draws the deck table on
/// the frame after the background read lands, not before it.
#[test]
fn a_deferred_launch_fills_the_deck_table_from_the_background_read()
-> Result<(), String> {
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    let path = directory.path().join("collection.anki2");
    let mut store = ranki_storage::Collection::create(&path)
        .map_err(|error| error.to_string())?;
    let model = store
        .ensure_model(StockModelKind::Basic)
        .map_err(|error| error.to_string())?;
    let deck = store
        .create_deck("Seeded")
        .map_err(|error| error.to_string())?;
    for index in 0..3 {
        let _ = store
            .add_note(&NewNote {
                model_id: model.id,
                deck_id: deck.id,
                fields: vec![
                    format!("Question {index}?"),
                    format!("Answer {index}!"),
                ],
                tags: Vec::new(),
            })
            .map_err(|error| error.to_string())?;
    }
    let mut options = Options::default();
    options.paths.collection = path;
    let mut rt = runtime(State::launch_loading(Launch {
        store: Box::new(store),
        options,
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
        shared_update: None,
    }));

    assert!(rt.state.startup_load.pending(), "the read is still owed");
    assert!(rt.state.decks.is_empty(), "no deck list on the first frame");
    let first = by_key(&rt, "decks-pending");
    assert_eq!(first.role, "group");
    assert!(
        !row_keys(&rt).iter().any(|key| key.starts_with("deck-row-")),
        "no rows before the read lands"
    );

    let waker: rune::Waker = Arc::new(|| {});
    rt.update(|state, _tx| start_startup_load(state, waker));
    let mut waited = 0;
    while rt.state.startup_load.pending() && waited < 500 {
        thread::sleep(Duration::from_millis(2));
        rt.frame(0.02);
        waited += 1;
    }

    assert!(!rt.state.startup_load.pending(), "the read landed");
    rt.frame(0.02);
    assert_eq!(rt.state.decks.len(), 1, "one deck was read");
    assert_eq!(rt.state.decks_ui.totals.new_cards, 3, "three new cards");
    let row = by_key(&rt, "deck-row-Seeded");
    assert_eq!(row.role, "button");
    assert!(
        !row_keys(&rt).iter().any(|key| key == "decks-pending"),
        "the loading panel is gone"
    );
    Ok(())
}

/// A read that a collection change overtook is dropped: the window reads its
/// own store, so a deck written while the read was in flight still shows.
#[test]
fn a_read_the_collection_moved_under_keeps_the_newer_decks()
-> Result<(), String> {
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    let path = directory.path().join("collection.anki2");
    let store = ranki_storage::Collection::create(&path)
        .map_err(|error| error.to_string())?;
    let mut options = Options::default();
    options.paths.collection = path.clone();
    let mut rt = runtime(State::launch_loading(Launch {
        store: Box::new(store),
        options,
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
        shared_update: None,
    }));

    let waker: rune::Waker = Arc::new(|| {});
    rt.update(|state, _tx| start_startup_load(state, waker));
    // The read finishes into its slot, unpolled, and a write a startup sync
    // download would make lands before the next frame adopts it.
    thread::sleep(Duration::from_millis(200));
    let mut writer = ranki_storage::Collection::open(&path)
        .map_err(|error| error.to_string())?;
    writer
        .create_deck("Downloaded")
        .map_err(|error| error.to_string())?;
    drop(writer);

    let mut waited = 0;
    while rt.state.startup_load.pending() && waited < 500 {
        thread::sleep(Duration::from_millis(2));
        rt.frame(0.02);
        waited += 1;
    }

    assert!(!rt.state.startup_load.pending(), "the read landed");
    rt.frame(0.02);
    assert_eq!(
        rt.state.decks.len(),
        1,
        "the deck written under the read is the one shown"
    );
    assert_eq!(rt.state.decks[0].name, "Downloaded");
    assert_eq!(rt.state.decks_ui.totals.total_cards, 0, "no stale counts");
    Ok(())
}

fn row_keys(rt: &Rt) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter(|element| !element.exiting)
        .filter_map(|element| element.key)
        .collect()
}

/// The tooltip a field with this label carries.
fn field_help(rt: &Rt, label: &str) -> Result<String, String> {
    rt.elements()
        .into_iter()
        .find(|element| {
            !element.exiting
                && element.label.as_deref() == Some(label)
                && element.help.is_some()
        })
        .and_then(|element| element.help)
        .ok_or_else(|| format!("the {label:?} field has no tooltip"))
}

#[test]
fn the_deck_options_dialog_explains_its_numbers() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    click_key(&mut f.rt, &format!("decks-menu-{}-trigger", f.deck))?;
    click_label(&mut f.rt, "Options")?;
    f.rt.frame(STEP);
    assert_eq!(
        f.rt.state.deck_options.deck,
        Some(f.deck),
        "the options dialog did not open"
    );

    for (label, wanted) in [
        (
            "New cards/day",
            "Cards this deck introduces each day. They become reviews once you learn them.",
        ),
        (
            "Reviews/day",
            "The most review cards this deck shows in a day. The rest wait for tomorrow.",
        ),
        (
            "Learning steps",
            "Waits for a new card, as in 1m 10m. The last step graduates the card.",
        ),
        (
            "Relearning steps",
            "Waits for a forgotten card. 10m brings it back ten minutes later.",
        ),
        (
            "Desired retention",
            "The share of due cards you want to remember. Higher means shorter intervals and more reviews.",
        ),
    ] {
        assert_eq!(
            field_help(&f.rt, label)?,
            wanted,
            "the {label:?} field explains itself"
        );
    }

    let retention =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                !element.exiting
                    && element.role == "textbox"
                    && element.label.as_deref() == Some("Desired retention")
                    && element.help.is_some()
            })
            .ok_or("no desired retention field")?;
    f.rt.pointer_move(
        retention.rect[0] + retention.rect[2] * 0.5,
        retention.rect[1] + retention.rect[3] * 0.5,
    );
    for _ in 0..24 {
        f.rt.frame(1.0 / 60.0);
    }
    let (tip, _) =
        f.rt.help_tooltip()
            .ok_or("the resting field showed no tooltip")?;
    assert!(
        tip.contains("shorter intervals"),
        "the tooltip says what retention costs: {tip:?}"
    );

    let caption =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                !element.exiting
                    && element
                        .text
                        .as_deref()
                        .is_some_and(|text| text.starts_with("Next 30 days at"))
            })
            .ok_or("no estimate caption")?;
    assert_eq!(
        caption.help.as_deref(),
        Some(
            "The reviews FSRS expects over the next 30 days at this retention."
        ),
        "the estimate explains what its bars count"
    );
    Ok(())
}

#[test]
fn the_deck_menu_rows_carry_an_icon() -> Result<(), String> {
    let mut f = decks_fixture()?;
    click_key(&mut f.rt, &format!("decks-menu-{}-trigger", f.deck))?;
    f.rt.frame(STEP);
    assert_menu_rows(&f.rt, &format!("decks-menu-{}", f.deck));
    Ok(())
}

/// The page bar used to be a kit overlay: it faded to nothing a moment after
/// the last scroll, in a thumb the page fill swallowed, and its strip ran from
/// the window's top edge to its bottom, behind the window's corner. It now
/// shows whenever the page overflows, reads against the page in either
/// appearance, and keeps clear of both ends and the window's end edge.
#[test]
fn the_decks_page_scroll_bar_stays_up_and_off_the_window_edge()
-> Result<(), String> {
    for appearance in [ThemeChoice::Dark, ThemeChoice::Light] {
        page_scroll_bar_covers(appearance)?;
    }
    Ok(())
}

fn page_scroll_bar_covers(appearance: ThemeChoice) -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, _| state.options.theme = appearance);
    for index in 0..40 {
        let _ =
            f.rt.state
                .store
                .create_deck(&format!("Aaa {index:02}"))
                .map_err(|error| error.to_string())?;
    }
    f.rt.update(|state, _| {
        state.reload_collection();
        decks::refresh(state);
    });
    f.rt.frame(STEP);

    let page = by_key(&f.rt, "decks-scroll").fill;
    assert_eq!(
        page.luminance() > 0.5,
        appearance == ThemeChoice::Light,
        "the scene paints the {appearance:?} page"
    );
    let what = format!("the decks page bar, {appearance:?}");
    let thumb = assert_bar_shows(&f.rt, "decks-scroll", &what)?;
    let (width, height) = (f.rt.state.width, f.rt.state.height);
    let gap = SCROLL_BAR_GAP;
    assert!(
        thumb.rect[1] >= gap - EPS,
        "the thumb starts {} points down the window's top edge",
        thumb.rect[1]
    );
    assert!(
        thumb.rect[0] + thumb.rect[2] <= width - gap + EPS,
        "the thumb reaches {} points to the window's end edge",
        width - thumb.rect[0] - thumb.rect[2]
    );

    // Rows mount and measure as the table scrolls, so the end moves under the
    // scroll until it settles.
    for _ in 0..4 {
        f.rt.update(|_, tx| tx.scroll_to_bottom_instant("decks-scroll"));
        f.rt.frame(STEP);
    }
    let (_, thumb) = scroll_bar(&f.rt, "decks-scroll")?;
    assert!(
        thumb.rect[1] + thumb.rect[3] <= height - gap + EPS,
        "the thumb reaches {} points past the window's bottom edge",
        thumb.rect[1] + thumb.rect[3] - height
    );
    Ok(())
}

/// A deck holding a subdeck, with another deck right below it.
fn folding_decks_fixture() -> Result<Fixture, String> {
    let mut f = seed(1, no_save())?;
    f.rt.state
        .store
        .create_deck("Seeded::Child")
        .map_err(|error| error.to_string())?;
    f.rt.state
        .store
        .create_deck("Zulu")
        .map_err(|error| error.to_string())?;
    f.rt.update(|state, _| {
        state.reload_collection();
        decks::refresh(state);
    });
    f.rt.frame(STEP);
    Ok(f)
}

#[test]
fn opening_a_deck_lands_its_subdecks_at_once() -> Result<(), String> {
    let mut f = folding_decks_fixture()?;
    click_key(&mut f.rt, "decks-chevron-Seeded")?;
    f.rt.frame(STEP);

    let child = by_key(&f.rt, "deck-row-Seeded::Child");
    assert_eq!(child.opacity, 1.0, "the opened subdeck is still fading in");
    assert_near(child.rect[3], 56.0, "an opened subdeck row height");
    let below = by_key(&f.rt, "deck-row-Zulu");
    assert_near(
        child.rect[1] + child.rect[3],
        below.rect[1],
        "the deck below follows the subdeck at once",
    );
    Ok(())
}

#[test]
fn closing_a_deck_folds_its_subdecks_while_the_next_deck_rises()
-> Result<(), String> {
    let mut f = folding_decks_fixture()?;
    click_key(&mut f.rt, "decks-chevron-Seeded")?;
    f.rt.frame(STEP);
    let row_height = by_key(&f.rt, "deck-row-Seeded::Child").rect[3];
    let below_y = by_key(&f.rt, "deck-row-Zulu").rect[1];

    click_key(&mut f.rt, "decks-chevron-Seeded")?;

    let folding =
        f.rt.elements()
            .into_iter()
            .find(|element| {
                element.key.as_deref() == Some("deck-row-Seeded::Child")
            })
            .ok_or("the closing subdeck is gone before its fold")?;
    assert!(
        folding.opacity > 0.0 && folding.opacity < 1.0,
        "the closing subdeck should be partway through its fade"
    );
    assert!(
        folding.rect[3] < row_height - 1.0,
        "the closing subdeck should fold shut: {} of {row_height}",
        folding.rect[3]
    );
    let rising = by_key(&f.rt, "deck-row-Zulu").rect[1];
    assert!(
        rising < below_y - 5.0,
        "the next deck should rise {} while the subdeck folds, it moved {}",
        below_y - rising,
        rising - below_y
    );

    for _ in 0..4 {
        f.rt.frame(0.05);
    }
    assert!(
        !f.rt.elements().iter().any(|element| {
            !element.exiting
                && element.key.as_deref() == Some("deck-row-Seeded::Child")
        }),
        "the folded subdeck is still drawn"
    );
    Ok(())
}

/// Anki's deck export asks two questions before it picks a file.
#[test]
fn the_export_dialog_starts_with_scheduling_off_and_media_on()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    click_key(&mut f.rt, &format!("decks-menu-{}-trigger", f.deck))?;
    click_label(&mut f.rt, "Export .apkg")?;
    f.rt.frame(STEP);
    let export =
        f.rt.state
            .decks_ui
            .export
            .ok_or("the export menu item opened no dialog")?;
    assert_eq!(
        export.deck, f.deck,
        "the dialog exports the deck it opened on"
    );
    assert!(!export.with_scheduling, "scheduling starts off");
    assert!(export.with_media, "media starts on");

    click_key(&mut f.rt, "deck-export-scheduling")?;
    f.rt.frame(STEP);
    let export = f.rt.state.decks_ui.export.ok_or("the switch closed it")?;
    assert!(export.with_scheduling, "the scheduling switch turns on");

    click_key(&mut f.rt, "deck-export-media")?;
    f.rt.frame(STEP);
    let export = f.rt.state.decks_ui.export.ok_or("the switch closed it")?;
    assert!(!export.with_media, "the media switch turns off");
    Ok(())
}

#[test]
fn cancelling_the_export_picker_keeps_the_dialog_and_its_choices()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    click_key(&mut f.rt, &format!("decks-menu-{}-trigger", f.deck))?;
    click_label(&mut f.rt, "Export .apkg")?;
    f.rt.frame(STEP);
    click_key(&mut f.rt, "deck-export-scheduling")?;
    f.rt.frame(STEP);

    click_key(&mut f.rt, "deck-export-submit")?;
    assert!(f.rt.file_dialog().is_some(), "Export opens the picker");
    f.rt.resolve_file_dialog_handle(None)
        .map_err(|error| error.to_string())?;
    f.rt.frame(STEP);

    let export =
        f.rt.state
            .decks_ui
            .export
            .ok_or("cancelling the picker closed the dialog")?;
    assert!(export.with_scheduling, "the choices outlive the picker");
    Ok(())
}

/// An apkg import asks what comes along before it merges.
#[test]
fn the_import_dialog_starts_with_scheduling_off_and_media_on()
-> Result<(), String> {
    let mut f = seed(1, no_save())?;
    click_key(&mut f.rt, "decks-import")?;
    let package = f.dir.path().join("shared.apkg");
    f.rt.resolve_file_dialog_handle(Some(FileHandle::from_path(&package)))
        .map_err(|error| error.to_string())?;
    f.rt.frame(STEP);
    {
        let import =
            f.rt.state
                .decks_ui
                .import
                .as_ref()
                .ok_or("the picker opened no dialog")?;
        assert_eq!(import.path, package, "the dialog keeps the package");
        assert!(!import.with_scheduling, "scheduling starts off");
        assert!(import.with_media, "media starts on");
    }

    click_key(&mut f.rt, "deck-import-scheduling")?;
    f.rt.frame(STEP);
    {
        let import =
            f.rt.state
                .decks_ui
                .import
                .as_ref()
                .ok_or("the switch closed it")?;
        assert!(import.with_scheduling, "the scheduling switch turns on");
    }

    click_key(&mut f.rt, "deck-import-media")?;
    f.rt.frame(STEP);
    {
        let import =
            f.rt.state
                .decks_ui
                .import
                .as_ref()
                .ok_or("the switch closed it")?;
        assert!(!import.with_media, "the media switch turns off");
    }

    click_key(&mut f.rt, "deck-import-submit")?;
    assert!(
        f.rt.state.decks_ui.import.is_none(),
        "Import takes the dialog and starts the merge"
    );
    Ok(())
}

/// A colpkg replaces the collection, so it never reaches the merge dialog.
#[test]
fn picking_a_colpkg_is_refused_before_the_merge_dialog() -> Result<(), String> {
    let mut f = seed(1, no_save())?;
    let package = f.dir.path().join("backup.colpkg");
    ranki_format::export_colpkg(
        &f.dir.path().join("collection.anki2"),
        &f.dir.path().join("collection.media"),
        &package,
    )
    .map_err(|error| error.to_string())?;

    click_key(&mut f.rt, "decks-import")?;
    f.rt.resolve_file_dialog_handle(Some(FileHandle::from_path(&package)))
        .map_err(|error| error.to_string())?;
    f.rt.frame(STEP);

    assert!(
        f.rt.state.decks_ui.import.is_none(),
        "a restore has no merge choices"
    );
    assert!(!f.rt.state.import_running, "nothing starts");
    assert!(
        f.rt.state
            .toasts
            .iter()
            .any(|toast| toast.text.contains(".colpkg")),
        "the refusal names the package: {:?}",
        f.rt.state
            .toasts
            .iter()
            .map(|toast| &toast.text)
            .collect::<Vec<_>>()
    );
    Ok(())
}
