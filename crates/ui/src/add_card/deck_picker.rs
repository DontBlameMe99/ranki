use ranki_model::Id;
use rune::{Color, El, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components, icons,
    theme::{self, Bordered, Pad, Rounding},
};

use super::style as s;

const DECK_COMBO_KEY: &str = "add-deck-picker";
const MENU_MIN_WIDTH: f32 = 320.0;
const LIST_MAX_HEIGHT: f32 = 220.0;

const fn option_ink(chosen: bool, ink: Color, muted: Color) -> Color {
    if chosen { ink } else { muted }
}

struct DeckCombo<'a> {
    state: &'a AppState,
    options: &'a [kit::ComboboxOption],
    hues: Vec<(String, Color)>,
    trigger: Option<El>,
}

impl DeckCombo<'_> {
    fn build(self) -> kit::Combobox<AppState> {
        let DeckCombo {
            state,
            options,
            hues,
            trigger,
        } = self;
        let colors = state.colors();
        let current = state.add.deck_id.map(|id| id.to_string());
        let text_ink = colors.text;
        let mauve_ink = colors.mauve;
        let mut combo = kit::Combobox::new(
            DECK_COMBO_KEY,
            &state.add.deck_combo,
            options,
            |s: &mut AppState| &mut s.add.deck_combo,
        )
        .label("Choose a deck")
        .current(current.as_deref())
        .search_placeholder("Search decks")
        .search_label("Search decks")
        .empty_message("No decks match")
        .match_trigger_width()
        .menu_min_width(MENU_MIN_WIDTH)
        .max_height(LIST_MAX_HEIGHT)
        .show_check(false)
        .surface_fill(colors.mantle)
        .filter(|option, query| {
            let folded = query.trim().to_lowercase();
            let display = folded.replace("::", " \u{203a} ");
            let raw = option.label.replace(" \u{203a} ", "::").to_lowercase();
            folded.is_empty()
                || raw.contains(&folded)
                || option.label.to_lowercase().contains(&display)
        })
        .option_leading(move |option| {
            hues.iter()
                .find(|(id, _)| *id == option.id)
                .map(|(_, hue)| components::icon(&icons::BOOK, 16.0, *hue))
        })
        .render_option(move |option, chosen| {
            option_label(
                option,
                OptionInk {
                    chosen,
                    ink: mauve_ink,
                    muted: text_ink,
                },
            )
        })
        .on_choose(|s: &mut AppState, id: &str, _tx: &mut Tx| {
            select_deck(s, id);
        });
        if let Some(el) = trigger {
            combo = combo.trigger(el);
        }
        combo
    }
}

#[derive(Clone, Copy)]
struct OptionInk {
    chosen: bool,
    ink: Color,
    muted: Color,
}

fn option_label(option: &kit::ComboboxOption, spec: OptionInk) -> El {
    components::deck_path(&option.label)
        .truncate()
        .color(option_ink(spec.chosen, spec.ink, spec.muted))
}

pub(super) fn deck_trigger(state: &AppState, kit: &kit::Kit) -> El {
    DeckCombo {
        state,
        options: &[],
        hues: Vec::new(),
        trigger: Some(deck_button(state)),
    }
    .build()
    .build_trigger(kit)
}

pub(super) fn deck_overlay(
    state: &AppState,
    kit: &kit::Kit,
    layer: &mut Vec<El>,
) {
    if !state.add.deck_combo.is_open() {
        return;
    }
    let colors = state.colors();
    let options: Vec<kit::ComboboxOption> = state
        .decks
        .iter()
        .map(|deck| {
            kit::ComboboxOption::new(
                deck.id.to_string(),
                components::deck_label(&deck.name),
            )
        })
        .collect();
    let hues: Vec<(String, Color)> = state
        .decks
        .iter()
        .map(|deck| (deck.id.to_string(), theme::deck_hue(&deck.name, colors)))
        .collect();
    let mut row_kit = kit.clone();
    row_kit.metrics.popup_row = Some(kit::PopupRowMetrics {
        height: theme::BUTTON_HEIGHT,
        radius: Rounding::Control.px(),
    });
    DeckCombo {
        state,
        options: &options,
        hues,
        trigger: None,
    }
    .build()
    .build_overlay(&row_kit, layer);
}

fn deck_button(state: &AppState) -> El {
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

pub(super) fn select_deck(state: &mut AppState, value: &str) {
    if let Ok(deck_id) = value.parse::<Id>()
        && state.decks.iter().any(|deck| deck.id == deck_id)
    {
        state.add.deck_id = Some(deck_id);
        state.add.errors.remove("deck");
    }
}
