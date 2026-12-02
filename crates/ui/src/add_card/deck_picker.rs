//! Deck picker: the header button and the searchable deck list it opens.

use rune::{El, Tx, col, row, text};
use rune_kit as kit;

use crate::{app::State as AppState, components, icons, theme};

use super::style as s;

pub(super) fn deck_button(state: &AppState, _kit: &kit::Kit) -> El {
    let colors = state.colors();
    let deck = state
        .add
        .deck_id
        .and_then(|id| state.decks.iter().find(|item| item.id == id));
    let hue = deck.map_or(colors.overlay, |chosen| {
        theme::deck_hue(&chosen.name, colors)
    });
    let name = deck.map_or_else(
        || "Choose a deck".to_owned(),
        |chosen| chosen.name.replace("::", " › "),
    );
    let mut name_row = row().gap(4.0).items_center();
    let mut parts = name.split(" › ");
    if let Some(root) = parts.next() {
        name_row = name_row.child(
            text(root.to_owned())
                .font(s::deck_name())
                .color(colors.text)
                .truncate(),
        );
    }
    for part in parts {
        name_row = name_row
            .child(text("›").font(s::font(15.0, 400.0)).color(colors.subtext))
            .child(
                text(part.to_owned())
                    .font(s::deck_name())
                    .color(colors.text)
                    .truncate(),
            );
    }
    row()
        .key("add-deck-picker")
        .role("button")
        .label("Choose a deck")
        .min_w(s::DECK_MIN_W)
        .min_h(s::DECK_MIN_H)
        .px(s::DECK_PAD_X)
        .py(s::DECK_PAD_Y)
        .gap(s::HEADER_GAP)
        .items_center()
        .justify_between()
        .radius(s::DECK_RADIUS)
        .fill(colors.surface0)
        .cursor(rune::Cursor::Pointer)
        .on_layout_tx(|s: &mut AppState, rect, _| {
            s.add.deck_anchor = rect;
        })
        .on_press_tx(|s: &mut AppState, tx: &mut Tx| {
            s.add.deck_picker = !s.add.deck_picker;
            s.add.deck_filter.replace_text(String::new());
            tx.instant();
        })
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(s::SECTION_GAP)
                .items_center()
                .child(components::icon_tile(hue, &icons::DECK_BOOK))
                .child(
                    col()
                        .min_w(0.0)
                        .child(
                            text("DECK")
                                .font(s::deck_eyebrow())
                                .color(colors.subtext),
                        )
                        .child(name_row),
                ),
        )
        .child(components::icon(&icons::CHEVRON_THIN, 20.0, colors.text))
}

/// Searchable deck list, anchored under the deck button.
pub(super) fn deck_popup(state: &AppState, kit: &kit::Kit) -> El {
    let colors = state.colors();
    let query = state.add.deck_filter.text.trim().to_lowercase();
    let mut list = col()
        .gap(theme::SPACE_INLINE)
        .max_h(220.0)
        .scroll(rune::ScrollSpec::default());
    let mut visible: usize = 0;
    for (index, deck) in state.decks.iter().enumerate() {
        if !query.is_empty() && !deck.name.to_lowercase().contains(&query) {
            continue;
        }
        visible = visible.saturating_add(1);
        let selected = state.add.deck_id == Some(deck.id);
        let name = deck.name.replace("::", "  ›  ");
        list =
            list.child(
                row()
                    .key(format!("add-deck-{index}"))
                    .role("button")
                    .label(name.clone())
                    .help(format!("Adds the card to {}.", deck.name))
                    .h(theme::COMPACT_BUTTON_HEIGHT)
                    .px(theme::SPACE_RELATED)
                    .gap(theme::SPACE_GROUP)
                    .items_center()
                    .radius(10.0)
                    .fill(if selected {
                        theme::alpha(colors.mauve, 0.18)
                    } else {
                        colors.base
                    })
                    .color(if selected { colors.mauve } else { colors.text })
                    .cursor(rune::Cursor::Pointer)
                    .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                        select_deck(s, index);
                        tx.instant();
                    })
                    .child(components::icon(
                        &icons::BOOK,
                        16.0,
                        theme::deck_hue(&deck.name, colors),
                    ))
                    .child(text(name).grow(1.0).truncate().color(
                        if selected { colors.mauve } else { colors.text },
                    )),
            );
    }
    if visible == 0 {
        list = list.child(
            text("No decks match")
                .color(colors.overlay)
                .padding(theme::SPACE_RELATED),
        );
    }
    let [x, y, w, h] = state.add.deck_anchor;
    components::popup(
        colors,
        "add-deck-popup",
        x,
        y + h + theme::SPACE_INLINE,
        w.max(320.0),
    )
    .gap(theme::SPACE_INLINE)
    .padding(theme::SPACE_RELATED)
    .radius(16.0)
    .shadow(4.0, 16.0, colors.crust)
    .child(
        kit::TextInput::new(&state.add.deck_filter)
            .width(None)
            .placeholder("Search decks")
            .label("Search decks")
            .on_edit(|s: &mut AppState| &mut s.add.deck_filter)
            .build(kit),
    )
    .child(list)
}

pub(super) fn select_deck(state: &mut AppState, index: usize) {
    if let Some(deck) = state.decks.get(index) {
        state.add.deck_id = Some(deck.id);
        state.add.deck_picker = false;
        state.add.errors.remove("deck");
    }
}
