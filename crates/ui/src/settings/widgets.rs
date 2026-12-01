//! Settings widgets: cards, rows, and the controls shared by settings views.

use rune::{Color, Cursor, El, Tx, col, row};

use crate::{
    components::ButtonTone,
    theme::{
        BUTTON_HEIGHT, BUTTON_TEXT_SIZE, CONTROL_RADIUS, PANEL_RADIUS, Palette,
        SPACE_GROUP, SPACE_RELATED, SPACE_SECTION, Style, TEXT_CAPTION,
        TEXT_LABEL, TEXT_OVERLINE, text_style,
    },
};

/// Room for a number field's value, its unit, and its two step buttons.
pub const STEPPER_WIDTH: f32 = 170.0;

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
        .px(28.0)
        .pt(6.0)
        .pb(8.0)
        .gap(0.0)
        .radius(PANEL_RADIUS)
        .fill(colors.base)
        .border(1.0, colors.surface0)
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
        .gap(3.0)
        .child(rune::text(label).font(TEXT_LABEL).color(colors.text))
        .children(description.map(|copy| {
            rune::text(copy)
                .font(TEXT_CAPTION)
                .color(colors.subtext)
                .wrap()
                .max_w(440.0)
        }));
    row_shell(compact, name, control, colors)
}

/// An uppercase divider that starts a subsection inside a card.
#[must_use]
pub fn subsection(colors: Palette, label: &'static str) -> El {
    col()
        .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface0)
        .border_layout()
        .pt(20.0)
        .pb(4.0)
        .child(
            rune::text(label)
                .font(TEXT_OVERLINE.lh(16.0))
                .color(colors.mauve)
                .text_case(rune::TextCase::Uppercase)
                .mb(2.0),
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
        .color(colors.subtext)
        .wrap()
        .mt(top)
        .mb(SPACE_RELATED)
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
            (colors.surface0, colors.surface0, colors.text, 500.0)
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
        colors.surface0,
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
        .px(18.0)
        .radius(CONTROL_RADIUS)
        .fill(fill)
        .border(1.0, border)
        .border_layout()
        .items_center()
        .gap(SPACE_GROUP)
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
        .gaps(SPACE_SECTION, SPACE_SECTION)
        .py(14.0)
        .min_h(76.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface0)
        .border_layout();
    let wrapped = if compact { shell.flex_wrap() } else { shell };
    wrapped.child(label).child(control)
}
