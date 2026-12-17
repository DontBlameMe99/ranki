use std::rc::Rc;

use crate::app::State as AppState;
use crate::theme::{MOBILE_NAV_HEIGHT, Pad as _, Space, is_mobile_width};
use rune::{Cursor, Cx, El, Tx};

pub use ranki_components::*;

pub type Page = ranki_components::Page<AppState>;

pub type Modal = ranki_components::Modal<AppState>;

pub type Segmented = ranki_components::Segmented<AppState>;

pub type SearchBar<'a> = ranki_components::SearchBar<'a, AppState>;

pub trait BuildButton {
    fn app(self, label: impl Into<String>) -> El;
}

impl BuildButton for Button {
    fn app(self, label: impl Into<String>) -> El {
        self.build::<AppState>(label)
    }
}

impl BuildButton for IconButton {
    fn app(self, label: impl Into<String>) -> El {
        self.build::<AppState>(label)
    }
}

pub trait BuildToolbarButton {
    fn app(
        self,
        key: &'static str,
        handler: impl Fn(&mut AppState, &mut Tx) + 'static,
    ) -> El;
}

impl BuildToolbarButton for ToolbarButton {
    fn app(
        self,
        key: &'static str,
        handler: impl Fn(&mut AppState, &mut Tx) + 'static,
    ) -> El {
        self.build::<AppState>(key, handler)
    }
}

#[must_use]
pub fn interaction(shades: Shades, element: El) -> El {
    ranki_components::interaction::<AppState>(shades, element)
}

#[must_use]
pub fn pressable(shades: Shades, element: El) -> El {
    ranki_components::pressable::<AppState>(shades, element)
}

#[must_use]
pub fn text_field(field: El) -> El {
    field.role("textbox").cursor(Cursor::Default)
}

#[must_use]
pub fn dialog_body(body: El) -> El {
    body.preserve_focus_on_press(true)
        .cursor(Cursor::Default)
        .on_background_press(|_: &mut AppState| {})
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
