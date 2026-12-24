use std::rc::Rc;

use crate::app::State as AppState;
use crate::theme::{MOBILE_NAV_HEIGHT, Pad as _, Space, is_mobile_width};
use crate::{field, popup, screen, segmented, tone};
use rune::{Cursor, Cx, El, Tx};

pub use crate::badge::{
    IconButton, icon, icon_tile, keycap, keycap_tinted, status_dot,
};
pub use crate::button::{Button, ToolbarButton, button_keycap};
pub use crate::deck::{label as deck_label, path as deck_path};
pub use crate::field::{
    LabelledField, LineInput, SEARCH_WIDTH, SearchLayout, divider,
};
pub use crate::look::{kit, tooltip_look};
pub use crate::popup::{
    DialogKeys, PopupPlacement, close_on_outside_press, modal_actions,
    modal_scrim, pad_layer_bottom, popup, popup_backdrop,
};
pub use crate::screen::{
    CardHeader, EmptyState, PageHeader, page_title, scrolling_panel,
};
pub use crate::tip::{Tip, tip_layer};
pub use crate::tone::{Shades, Tone, shades};

pub type Page = screen::Page<AppState>;

pub type Modal = popup::Modal<AppState>;

pub type Segmented = segmented::Segmented<AppState>;

pub type SearchBar<'a> = field::SearchBar<'a, AppState>;

#[must_use]
pub fn interaction(shades: Shades, element: El) -> El {
    tone::interaction::<AppState>(shades, element)
}

#[must_use]
pub fn pressable(shades: Shades, element: El) -> El {
    tone::pressable::<AppState>(shades, element)
}

#[must_use]
pub fn text_field(field: El) -> El {
    field.role("textbox").cursor(Cursor::Default)
}

#[must_use]
pub fn dialog_body<S: 'static>(body: El) -> El {
    body.preserve_focus_on_press(true)
        .cursor(Cursor::Default)
        .on_background_press(|_: &mut S| {})
}

#[must_use]
pub fn land(control: El) -> El {
    control.motion(rune::Spring::NONE)
}

#[derive(Clone, Copy)]
pub struct DialogBounds {
    pub max_width: f32,
    pub max_height: f32,
}

#[must_use]
pub fn dialog_size(
    state: &AppState,
    cx: &Cx<AppState>,
    bounds: DialogBounds,
) -> (f32, f32, bool) {
    let max_width = bounds.max_width;
    let max_height = bounds.max_height;

    let mobile = is_mobile_width(state.width);
    let reserved = if mobile { MOBILE_NAV_HEIGHT } else { 0.0 };
    let width = (state.width - 32.0).clamp(0.0, max_width);
    let viewport = cx.layout("root").map_or(state.height, |rect| rect[3]);
    let height = (viewport - 32.0 - reserved).clamp(0.0, max_height);
    (width, height, mobile)
}

pub type ToggleHandler = Box<dyn Fn(&mut AppState, &mut Tx)>;

pub struct ToggleRow<'a> {
    pub kit: &'a rune_kit::Kit,
    pub key: String,
    pub label: &'static str,
    pub label_el: El,
    pub help: &'static str,
    pub on: bool,
    pub toggle: ToggleHandler,
}

#[must_use]
pub fn toggle_row(spec: ToggleRow<'_>) -> El {
    let kit = spec.kit;
    let key = spec.key;
    let label = spec.label;
    let label_el = spec.label_el;
    let help = spec.help;
    let on = spec.on;
    let toggle = spec.toggle;
    let shared = Rc::new(toggle);
    let row_toggle = Rc::clone(&shared);
    rune::row()
        .on_press_tx(move |state, tx| row_toggle(state, tx))
        .min_h(44.0)
        .w_full()
        .min_w(0.0)
        .items_center()
        .justify_between()
        .gap_by(Space::BLOCK)
        .tip(help)
        .child(rune::col().grow(1.0).min_w(0.0).child(label_el))
        .child(
            rune_kit::Switch::new(on)
                .label(label)
                .hide_label()
                .on_toggle_tx(move |state, tx| shared(state, tx))
                .build(kit)
                .cursor(Cursor::Pointer)
                .key(key),
        )
}
