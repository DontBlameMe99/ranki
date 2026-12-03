//! Settings widgets: cards, rows, and the controls shared by settings views.

use crate::theme::Pad;
use crate::theme::Space;
use rune::{Color, Cursor, El, Tx, col, row};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components::ButtonTone,
    theme::{
        BUTTON_HEIGHT, BUTTON_TEXT_SIZE, Bordered, Edge, Palette, Rounding,
        Style, TEXT_CAPTION, TEXT_LABEL, TEXT_OVERLINE, control_border,
        muted_ink, text_style,
    },
};

/// Room for a number field's value, its unit, and its two step buttons.
pub const STEPPER_WIDTH: f32 = 170.0;

/// Vertical room a row keeps above and below its control. A body that ends in
/// a bare control pads its bottom by this too, so it ends like a row.
pub const ROW_PADDING_Y: Space = Space::BLOCK;

/// The kit for a control inside a settings card. The shared kit draws its
/// fields, tracks, and toggles from surface roles that stay under the 3:1 WCAG
/// asks of a control boundary on a card, so this one rims them with
/// [`control_border`] and lifts captions and unselected labels to
/// [`muted_ink`].
///
/// One rim serves every role: the field ring, the segmented track, and the
/// switch track all clear 3:1 against `base`, so they share a value instead of
/// the three-step ramp the shared kit draws.
#[must_use]
pub fn card_kit(state: &AppState) -> kit::Kit {
    let colors = state.colors();
    let mut kit = state.kit();
    kit.c.border_base = control_border(colors);
    kit.c.border_strong = control_border(colors);
    kit.c.text_muted = muted_ink(colors);
    kit.c.text_faint = muted_ink(colors);
    // An off track keeps its `surface1` fill, which the knob needs to read
    // against; a rim carries its boundary instead.
    let switch = kit::SwitchLook {
        track_border: 1.0,
        ..kit::SwitchLook::kit(&kit)
    };
    kit.metrics.switch_look = Some(switch);
    kit
}

/// A card surface and its one point rim.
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

/// A labelled setting with an optional description and its control.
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

/// An uppercase divider that starts a subsection inside a card.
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

/// A setting row whose label is already built by the caller.
#[expect(
    clippy::too_many_arguments,
    reason = "a row is its label, control, wrapping mode, and palette"
)]
#[must_use]
pub fn plain_row(compact: bool, label: El, control: El, colors: Palette) -> El {
    row_shell(compact, label, control, colors)
}

/// Explanatory copy below a control group.
#[must_use]
pub fn note(text: &'static str, colors: Palette, top: f32) -> El {
    rune::text(text)
        .font(TEXT_CAPTION)
        .color(muted_ink(colors))
        .wrap()
        .margin_t(Space::nearest(top))
        .margin_b(Space::RELATED)
}

/// A compact action button with a tone, label, and optional trailing art.
#[expect(
    clippy::too_many_arguments,
    reason = "a button is its key, label, tone, style, content, and handler"
)]
#[must_use]
pub fn button<S: 'static>(
    key: &'static str,
    label: impl Into<String>,
    tone: ButtonTone,
    style: Style,
    trailing: Option<El>,
    min_w: Option<f32>,
    on_press_tx: impl Fn(&mut S, &mut Tx) + Clone + 'static,
) -> El {
    let colors = style.colors;
    let (fill, border, ink, weight) = match tone {
        ButtonTone::Primary => (colors.mauve, colors.mauve, style.ink(), 600.0),
        ButtonTone::Neutral => {
            let border = control_border(colors);
            (colors.surface0, border, colors.text, 500.0)
        }
        ButtonTone::Danger => (colors.red, colors.red, style.ink(), 600.0),
    };
    action_button(
        key,
        label,
        fill,
        border,
        ink,
        weight,
        style,
        trailing,
        min_w,
        on_press_tx,
    )
}

/// A bordered button with a transparent fill.
#[expect(
    clippy::too_many_arguments,
    reason = "a ghost button is its key, label, style, content, and handler"
)]
#[must_use]
pub fn ghost_button<S: 'static>(
    key: &'static str,
    label: impl Into<String>,
    style: Style,
    trailing: Option<El>,
    min_w: Option<f32>,
    on_press_tx: impl Fn(&mut S, &mut Tx) + Clone + 'static,
) -> El {
    let colors = style.colors;
    action_button(
        key,
        label,
        Color::TRANSPARENT,
        control_border(colors),
        colors.text,
        500.0,
        style,
        trailing,
        min_w,
        on_press_tx,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "a button is its paint, label, content, and handler"
)]
fn action_button<S: 'static>(
    key: &'static str,
    label: impl Into<String>,
    fill: Color,
    border: Color,
    ink: Color,
    weight: f32,
    style: Style,
    trailing: Option<El>,
    min_w: Option<f32>,
    on_press_tx: impl Fn(&mut S, &mut Tx) + Clone + 'static,
) -> El {
    let name = label.into();
    let has_trailing = trailing.is_some();
    let mut button = row()
        .role("button")
        .key(key)
        .label(name.clone())
        .focusable(true)
        .h(BUTTON_HEIGHT)
        .pad_x(Space::units(5))
        .rounded(Rounding::Control)
        .fill(fill)
        .rim(border)
        .border_layout()
        .items_center()
        .gap_by(Space::GROUP)
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, 2.0, style.colors.mauve)
        .on_press_tx(on_press_tx)
        .child(
            rune::text(name)
                .font(text_style(BUTTON_TEXT_SIZE, weight))
                .color(ink),
        )
        .children(trailing);
    if has_trailing {
        button.set_justify_between();
    }
    if let Some(width) = min_w {
        button.set_min_w(width);
    }
    button
}

#[expect(
    clippy::too_many_arguments,
    reason = "a row is its wrapping mode, label, control, and palette"
)]
fn row_shell(compact: bool, label: El, control: El, colors: Palette) -> El {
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
