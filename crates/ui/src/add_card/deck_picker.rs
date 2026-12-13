//! Deck picker: the header button and the searchable deck list it opens.

use crate::components::Tip;
use rune::{El, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components, icons,
    theme::{self, Bordered, Rounding},
};

use super::style as s;
use crate::theme::Pad;
use crate::theme::Space;

pub(super) fn deck_button(state: &AppState) -> El {
    let colors = state.colors();
    let deck = state
        .add
        .deck_id
        .and_then(|id| state.decks.iter().find(|item| item.id == id));
    let hue = deck.map_or(colors.overlay, |chosen| {
        theme::deck_hue(&chosen.name, colors)
    });
    let name = deck.map_or("Choose a deck", |chosen| chosen.name.as_str());
    row()
        .key("add-deck-picker")
        .role("button")
        .label("Choose a deck")
        .min_w(s::DECK_MIN_W)
        .min_h(s::DECK_MIN_H)
        .pad_x(s::DECK_PAD_X)
        .pad_y(s::DECK_PAD_Y)
        .gap_by(s::HEADER_GAP)
        .items_center()
        .justify_between()
        .rounded(Rounding::Control)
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
                .gap_by(s::SECTION_GAP)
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
                        .child(
                            components::deck_path(name)
                                .font(s::deck_name())
                                .color(colors.text)
                                .w_full()
                                .min_w(0.0)
                                .truncate()
                                .help_when_truncated(components::deck_label(
                                    name,
                                )),
                        ),
                ),
        )
        .child(components::icon(
            &icons::DECK_CHEVRON_DOWN,
            20.0,
            colors.text,
        ))
}

/// Searchable deck list, anchored under the deck button.
pub(super) fn deck_popup(state: &AppState, kit: &kit::Kit) -> El {
    let colors = state.colors();
    let query = state.add.deck_filter.text.trim().to_lowercase();
    let mut list = col()
        .gap_by(Space::INLINE)
        .max_h(220.0)
        .scroll(rune::ScrollSpec::default());
    let mut visible: usize = 0;
    for (index, deck) in state.decks.iter().enumerate() {
        if !query.is_empty() && !deck.name.to_lowercase().contains(&query) {
            continue;
        }
        visible = visible.saturating_add(1);
        let selected = state.add.deck_id == Some(deck.id);
        let ink = if selected { colors.mauve } else { colors.text };
        list = list.child(
            row()
                .key(format!("add-deck-{index}"))
                .role("button")
                .label(components::deck_label(&deck.name))
                .tip(format!(
                    "Adds the card to {}.",
                    components::deck_label(&deck.name)
                ))
                .h(theme::BUTTON_HEIGHT)
                .pad_x(Space::RELATED)
                .gap_by(Space::GROUP)
                .items_center()
                .rounded(Rounding::Control)
                .fill(if selected {
                    theme::alpha(colors.mauve, 0.18)
                } else {
                    colors.base
                })
                .color(ink)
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
                .child(
                    components::deck_path(&deck.name)
                        .grow(1.0)
                        .truncate()
                        .color(ink),
                ),
        );
    }
    if visible == 0 {
        list = list.child(
            text("No decks match")
                .color(colors.overlay)
                .pad(Space::RELATED),
        );
    }
    let [x, y, w, h] = state.add.deck_anchor;
    components::popup(
        colors,
        "add-deck-popup",
        x,
        y + h + Space::INLINE.px(),
        w.max(320.0),
    )
    .gap_by(Space::INLINE)
    .pad(Space::RELATED)
    .rounded(Rounding::Panel)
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
