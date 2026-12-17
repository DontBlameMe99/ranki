use rune::{Cx, El, Icon, TextStyle, Tx, col, row, text};

use crate::{
    app::{State as AppState, UiAction, View, dispatch},
    components::{self, pressable},
    icons,
    theme::{self, Bordered, Edge, Rounding},
};

use super::rail::{State, nav_shades};
use crate::theme::Pad;
use crate::theme::Space;

impl State {
    pub fn bottom_bar(state: &AppState, _cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let mut bar = row()
            .key("mobile-nav")
            .w_full()
            .h(theme::MOBILE_NAV_HEIGHT)
            .items_center()
            .gap_by(Space::INLINE)
            .pad_x(Space::INLINE)
            .pad_b(theme::MOBILE_NAV_INSET)
            .fill(colors.crust)
            .rim_on(Edge::Top, colors.surface0);
        for item in &TABS {
            bar = bar.child(tab(state, item));
        }
        bar
    }
}

struct TabItem {
    label: &'static str,
    glyph: &'static Icon,
    views: &'static [View],
    action: Option<UiAction>,
}

const TABS: [TabItem; 5] = [
    TabItem {
        label: "Decks",
        glyph: &icons::GRID,
        views: &[View::Decks],
        action: Some(UiAction::OpenDecks),
    },
    TabItem {
        label: "Browse",
        glyph: &icons::BOOK,
        views: &[View::Browse],
        action: Some(UiAction::OpenBrowse),
    },
    TabItem {
        label: "Add",
        glyph: &icons::PLUS,
        views: &[View::AddCard],
        action: Some(UiAction::OpenAdd),
    },
    TabItem {
        label: "Statistics",
        glyph: &icons::CHART,
        views: &[View::Statistics],
        action: Some(UiAction::OpenStatistics),
    },
    TabItem {
        label: "More",
        glyph: &icons::MORE,
        views: &[View::Settings, View::NoteTypes, View::Tags],
        action: None,
    },
];

fn tab(state: &AppState, item: &TabItem) -> El {
    let colors = state.colors();
    let selected = item.views.contains(&state.view);
    let shades = nav_shades(colors, selected);
    let picked = item.action.clone();
    pressable(
        shades,
        col()
            .key(format!("bottom-nav-{}", item.label))
            .grow(1.0)
            .min_w(theme::MOBILE_TOUCH_TARGET)
            .h(theme::MOBILE_TOUCH_TARGET)
            .gap_by(Space::INLINE)
            .items_center()
            .justify_center()
            .rounded(Rounding::Control)
            .fill(shades.fill)
            .color(shades.ink)
            .font(TextStyle::new(10.0, 600.0))
            .label(item.label)
            .on_press_tx(move |state: &mut AppState, tx: &mut Tx| match picked
                .clone()
            {
                Some(action) => dispatch(state, &action, tx),
                None => {
                    state.nav.more_open = true;
                }
            })
            .child(components::icon(item.glyph, 20.0, shades.ink))
            .child(text(item.label).color(shades.ink)),
    )
}

pub fn more_sheet(state: &AppState, layer: &mut Vec<El>) {
    if !state.nav.more_open {
        return;
    }
    let colors = state.colors();
    let style = theme::Style::new(colors, state.theme());
    let mut panel = col()
        .key("more-sheet")
        .role("dialog")
        .label("More")
        .w_full()
        .gap_by(Space::INLINE)
        .pad(Space::RELATED)
        .rounded(theme::Rounding::Panel)
        .fill(colors.mantle)
        .rim(colors.surface0)
        .child(more_item(MoreItem {
            style,
            key: "more-note-types",
            glyph: &icons::DECK_LAYERS,
            label: "Note types",
            action: UiAction::OpenNoteTypes,
        }))
        .child(more_item(MoreItem {
            style,
            key: "more-tags",
            glyph: &icons::TAG_THIN,
            label: "Tags",
            action: UiAction::OpenTags,
        }))
        .child(more_item(MoreItem {
            style,
            key: "more-settings",
            glyph: &icons::SETTINGS,
            label: "Settings",
            action: UiAction::OpenSettings,
        }));
    if theme::is_mobile_width(state.width) {
        panel = panel.margin_b(Space::nearest(theme::MOBILE_NAV_HEIGHT));
    }
    let scrim = components::modal_scrim("more-scrim", colors).on_press_tx(
        |state: &mut AppState, _tx: &mut Tx| {
            state.nav.more_open = false;
        },
    );
    layer.push(
        col()
            .key("more-layer")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .justify_end()
            .pad_x(Space::GROUP)
            .child(scrim)
            .child(panel),
    );
}

struct MoreItem {
    style: theme::Style,
    key: &'static str,
    glyph: &'static Icon,
    label: &'static str,
    action: UiAction,
}

fn more_item(spec: MoreItem) -> El {
    let style = spec.style;
    let key = spec.key;
    let glyph = spec.glyph;
    let label = spec.label;
    let action = spec.action;
    let colors = style.colors;
    let shades = nav_shades(colors, false);
    pressable(
        shades,
        row()
            .key(key)
            .role("button")
            .label(label)
            .w_full()
            .min_h(theme::MOBILE_TOUCH_TARGET)
            .items_center()
            .gap_by(Space::RELATED)
            .pad_x(Space::RELATED)
            .rounded(theme::Rounding::Control)
            .fill(shades.fill)
            .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                state.nav.more_open = false;
                dispatch(state, &action, tx);
            })
            .child(components::icon(glyph, 20.0, colors.text))
            .child(
                text(label)
                    .font(TextStyle::new(15.0, 600.0))
                    .color(colors.text)
                    .truncate()
                    .help_when_truncated(label)
                    .grow(1.0)
                    .min_w(0.0),
            ),
    )
}
