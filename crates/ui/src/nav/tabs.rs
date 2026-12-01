//! The phone bottom tab bar.

use rune::{Cx, El, Icon, TextStyle, Tx, col, row, text};

use crate::{
    app::{State as AppState, UiAction, View, dispatch},
    components::{self, pressable},
    icons, theme,
};

use super::rail::{State, nav_shades};

impl State {
    #[expect(
        clippy::unused_self,
        reason = "the nav module contract owns this method"
    )]
    pub fn bottom_bar(&self, state: &AppState, _cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let mut bar = row()
            .key("mobile-nav")
            .w_full()
            .h(theme::MOBILE_NAV_HEIGHT)
            .items_center()
            .gap(theme::SPACE_INLINE)
            .px(theme::SPACE_INLINE)
            .pb(theme::MOBILE_NAV_INSET)
            .fill(colors.crust)
            .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface0);
        for item in TABS {
            bar = bar.child(tab(state, item));
        }
        bar
    }
}

struct TabItem {
    label: &'static str,
    glyph: &'static Icon,
    view: View,
    action: UiAction,
}

const TABS: [TabItem; 5] = [
    TabItem {
        label: "Decks",
        glyph: &icons::GRID,
        view: View::Decks,
        action: UiAction::OpenDecks,
    },
    TabItem {
        label: "Browse",
        glyph: &icons::BOOK,
        view: View::Browse,
        action: UiAction::OpenBrowse,
    },
    TabItem {
        label: "Add",
        glyph: &icons::PLUS,
        view: View::AddCard,
        action: UiAction::OpenAdd,
    },
    TabItem {
        label: "Statistics",
        glyph: &icons::CHART,
        view: View::Statistics,
        action: UiAction::OpenStatistics,
    },
    TabItem {
        label: "Settings",
        glyph: &icons::SETTINGS,
        view: View::Settings,
        action: UiAction::OpenSettings,
    },
];
fn tab(state: &AppState, item: TabItem) -> El {
    let colors = state.colors();
    let selected = state.view == item.view;
    let shades = nav_shades(colors, selected);
    pressable(
        shades,
        col()
            .key(format!("bottom-nav-{}", item.label))
            .grow(1.0)
            .min_w(theme::MOBILE_TOUCH_TARGET)
            .h(theme::MOBILE_TOUCH_TARGET)
            .gap(theme::SPACE_INLINE)
            .items_center()
            .justify_center()
            .radius(10.0)
            .fill(shades.fill)
            .color(shades.ink)
            .font(TextStyle::new(10.0, 600.0))
            .label(item.label)
            .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                dispatch(state, item.action.clone(), tx);
            })
            .child(components::icon(item.glyph, 20.0, shades.ink))
            .child(text(item.label).color(shades.ink)),
    )
}
