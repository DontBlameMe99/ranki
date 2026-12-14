use crate::theme::Pad;
use crate::theme::Space;
use rune::{El, Tx, col, row};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components::{self, Tone},
    theme::{
        Bordered, Edge, Palette, Rounding, Style, TEXT_CAPTION, TEXT_LABEL,
        TEXT_OVERLINE, control_border, muted_ink,
    },
};

pub const STEPPER_WIDTH: f32 = 170.0;

pub const ROW_PADDING_Y: Space = Space::BLOCK;

#[must_use]
pub fn card_kit(state: &AppState) -> kit::Kit {
    let colors = state.colors();
    let mut kit = state.kit();
    kit.c.border_base = control_border(colors);
    kit.c.border_strong = control_border(colors);
    kit.c.text_muted = muted_ink(colors);
    kit.c.text_faint = muted_ink(colors);
    let switch = kit::SwitchLook {
        track_border: 1.0,
        ..components::look::switch_look(&kit)
    };
    kit.metrics.switch_look = Some(switch);
    kit
}

#[expect(
    clippy::too_many_arguments,
    reason = "a card is its palette, key, accessible name, and children"
)]
#[must_use]
pub fn card(
    colors: Palette,
    key: &'static str,
    label: &'static str,
    children: Vec<El>,
) -> El {
    col()
        .key(key)
        .role("region")
        .label(label)
        .pad_x(Space::units(7))
        .pad_t(Space::GROUP)
        .pad_b(Space::GROUP)
        .gap_by(Space::NONE)
        .rounded(Rounding::Panel)
        .fill(colors.base)
        .rim(colors.surface0)
        .border_layout()
        .children(children)
}

#[expect(
    clippy::too_many_arguments,
    reason = "a row is its label, description, control, wrapping mode, and palette"
)]
#[must_use]
pub fn setting_row(
    compact: bool,
    label: &'static str,
    description: Option<&'static str>,
    control: El,
    colors: Palette,
) -> El {
    let name = col()
        .shrink()
        .gap_by(Space::INLINE)
        .child(rune::text(label).font(TEXT_LABEL).color(colors.text))
        .children(description.map(|copy| {
            rune::text(copy)
                .font(TEXT_CAPTION)
                .color(muted_ink(colors))
                .wrap()
                .max_w(440.0)
        }));
    row_shell(compact, name, control, colors)
}

#[must_use]
pub fn subsection(colors: Palette, label: &'static str) -> El {
    col()
        .rim_on(Edge::Top, colors.surface0)
        .border_layout()
        .pad_t(Space::units(5))
        .pad_b(Space::INLINE)
        .child(
            rune::text(label)
                .font(TEXT_OVERLINE.lh(16.0))
                .color(colors.mauve)
                .text_case(rune::TextCase::Uppercase)
                .margin_b(Space::INLINE),
        )
}

#[must_use]
pub fn note(text: &'static str, colors: Palette, top: f32) -> El {
    rune::text(text)
        .font(TEXT_CAPTION)
        .color(muted_ink(colors))
        .wrap()
        .margin_t(Space::nearest(top))
        .margin_b(Space::RELATED)
}

#[expect(
    clippy::too_many_arguments,
    reason = "a button is its key, icon, label, tone, style, art, and handler"
)]
#[must_use]
pub fn button<S: 'static>(
    key: &'static str,
    glyph: &'static rune::Icon,
    label: impl Into<String>,
    tone: Tone,
    style: Style,
    trailing: Option<El>,
    min_w: Option<f32>,
    on_press_tx: impl Fn(&mut S, &mut Tx) + Clone + 'static,
) -> El {
    let mut button = components::button(style, tone, glyph, label)
        .key(key)
        .on_press_tx(on_press_tx);
    if let Some(art) = trailing {
        button = button.child(art);
    }
    if let Some(width) = min_w {
        button = button.min_w(width);
    }
    button
}

#[expect(
    clippy::too_many_arguments,
    reason = "a row is its wrapping mode, label, control, and palette"
)]
pub fn row_shell(compact: bool, label: El, control: El, colors: Palette) -> El {
    let shell = row()
        .items_center()
        .justify_between()
        .gap_by(Space::SECTION)
        .pad_y(ROW_PADDING_Y)
        .min_h(76.0)
        .rim_on(Edge::Top, colors.surface0)
        .border_layout();
    let wrapped = if compact { shell.flex_wrap() } else { shell };
    wrapped.child(label).child(control)
}
