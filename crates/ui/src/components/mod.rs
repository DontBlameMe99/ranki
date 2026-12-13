use crate::app::State as AppState;
use ranki_components::theme::MOBILE_TOUCH_TARGET;
use ranki_components::theme::Style;
use rune::{Cursor, Cx, El, Icon, Tx};

pub use ranki_components::*;

pub type Page = ranki_components::Page<AppState>;

pub type Modal = ranki_components::Modal<AppState>;

pub type Segmented = ranki_components::Segmented<AppState>;

pub type SearchBar<'a> = ranki_components::SearchBar<'a, AppState>;

#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a component takes its style, tone, glyph, label, and handler"
)]
pub fn button(
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    label: impl Into<String>,
) -> El {
    ranki_components::button::<AppState>(style, tone, glyph, label)
}

#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a component takes its style, tone, glyph, label, and handler"
)]
pub fn toolbar_button(
    style: Style,
    glyph: &'static Icon,
    label: &'static str,
    key: &'static str,
    handler: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    ranki_components::toolbar_button::<AppState>(
        style, glyph, label, key, handler,
    )
}

#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a component takes its style, tone, glyph, label, and handler"
)]
pub fn dialog_button(
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    key: impl Into<String>,
    label: impl Into<String>,
    keycap: Option<&'static str>,
) -> El {
    ranki_components::dialog_button::<AppState>(
        style, tone, glyph, key, label, keycap,
    )
}

#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a component takes its style, tone, glyph, label, and handler"
)]
pub fn icon_button(
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    label: impl Into<String>,
) -> El {
    ranki_components::icon_button::<AppState>(style, tone, glyph, label)
}

#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a component takes its style, tone, glyph, label, and handler"
)]
pub fn icon_action(
    style: Style,
    key: impl Into<String>,
    glyph: &'static Icon,
    label: &'static str,
    handler: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    icon_button(style, Tone::Ghost, glyph, label)
        .key(key)
        .size(MOBILE_TOUCH_TARGET, MOBILE_TOUCH_TARGET)
        .on_press_tx(handler)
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

#[expect(
    clippy::too_many_arguments,
    reason = "the window, its context, and the two caps are separate inputs"
)]
#[must_use]
pub fn dialog_size(
    state: &AppState,
    cx: &Cx<AppState>,
    max_width: f32,
    max_height: f32,
) -> (f32, f32, bool) {
    use crate::theme::{MOBILE_NAV_HEIGHT, is_mobile_width};

    let mobile = is_mobile_width(state.width);
    let reserved = if mobile { MOBILE_NAV_HEIGHT } else { 0.0 };
    let width = (state.width - 32.0).clamp(0.0, max_width);
    let viewport = cx.layout("root").map_or(state.height, |rect| rect[3]);
    let height = (viewport - 32.0 - reserved).clamp(0.0, max_height);
    (width, height, mobile)
}

#[expect(
    clippy::too_many_arguments,
    reason = "a toggle row takes its kit, style, key, label, help, state and action"
)]
#[must_use]
pub fn toggle_row(
    kit: &rune_kit::Kit,
    key: impl Into<String>,
    label: &'static str,
    label_el: El,
    help: &'static str,
    on: bool,
    toggle: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    use crate::theme::Pad as _;
    use crate::theme::Space;
    use std::sync::Arc;

    let shared = Arc::new(toggle);
    let row_toggle = Arc::clone(&shared);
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
                .key(key.into()),
        )
}
