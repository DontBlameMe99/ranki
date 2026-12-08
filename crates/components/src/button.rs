//! Action buttons: a leading icon, a label, and one of the five tones.
//!
//! A button always carries an icon. The icon says what the action does before
//! the label is read, and every button on a screen lines its words up the same
//! way. Labels shrink and truncate inside the button instead of pushing their
//! neighbours out of the row.

use rune::{Cursor, El, Icon, TextStyle, Tx, row, text};

use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{
    self, BUTTON_HEIGHT, BUTTON_PADDING_X, BUTTON_TEXT_SIZE, Bordered, Palette,
    Rounding, Style,
};

use super::{
    badge::{icon as badge_icon, keycap},
    tone::{Tone, interaction, pressable, shades},
};

/// The square an icon takes inside a button.
const GLYPH: f32 = 18.0;

/// A filled action button with a leading icon, `label` wide. Attach its
/// handler with `.on_press`.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a button is its style, tone, glyph, and label"
)]
pub fn button<S: 'static>(
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    label: impl Into<String>,
) -> El {
    let shades = shades(tone, style);
    let words = label.into();
    interaction::<S>(
        shades,
        boxed(shades.fill, shades.ink)
            .child(badge_icon(glyph, GLYPH, shades.ink))
            .child(
                text(words.clone())
                    .font(TextStyle::new(BUTTON_TEXT_SIZE, 600.0))
                    .color(shades.ink)
                    .min_w(0.0)
                    .truncate()
                    // A cut label gets its whole words back on hover. A label that
                    // fits says nothing the button does not already say.
                    .help_when_truncated(words),
            ),
    )
}

/// The box every action button shares, without its content.
fn boxed(fill: rune::Color, ink: rune::Color) -> El {
    row()
        .min_w(0.0)
        .shrink()
        .items_center()
        .justify_center()
        .gap_by(Space::GROUP)
        .focusable(true)
        .h(BUTTON_HEIGHT)
        .pad_x(BUTTON_PADDING_X)
        .rounded(Rounding::Control)
        .fill(fill)
        .color(ink)
        .cursor(Cursor::Pointer)
}

/// The quiet action in a screen's header: a leading icon, `label` text, and
/// key `key`. It keeps no fill until the pointer reaches it.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a toolbar button is its style, icon, label, key, and handler"
)]
pub fn toolbar_button<S: 'static>(
    style: Style,
    glyph: &'static Icon,
    label: &'static str,
    key: &'static str,
    handler: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let colors = style.colors;
    let shades = shades(Tone::Ghost, style);
    let text_style = theme::text_style(BUTTON_TEXT_SIZE, 500.0);
    pressable::<S>(
        shades,
        row()
            .key(key)
            .min_w(0.0)
            .shrink()
            .h(BUTTON_HEIGHT)
            .items_center()
            .justify_center()
            .gap_by(Space::GROUP)
            .pad_x(Space::units(5))
            .rounded(Rounding::Control)
            .fill(shades.fill)
            .font(text_style)
            .color(colors.text)
            .child(badge_icon(glyph, GLYPH, colors.text))
            .child(
                text(label)
                    .font(text_style)
                    .color(colors.text)
                    .min_w(0.0)
                    .truncate()
                    .help_when_truncated(label),
            )
            .on_press_tx(handler),
    )
}

/// Keycap tinted for the ink of a button with this tone.
#[must_use]
pub fn button_keycap(
    colors: Palette,
    tone: Tone,
    label: impl Into<String>,
) -> El {
    keycap(colors, tone.uses_accent_ink(), label)
}

/// A dialog action: a leading icon, `label`, its key, and an optional trailing
/// keycap. It sits beside another dialog action, so it keeps a rim and no fill
/// unless the caller asks for more weight.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a dialog button is its style, tone, key, label, and keycap"
)]
pub fn dialog_button<S: 'static>(
    style: Style,
    tone: Tone,
    glyph: &'static Icon,
    key: impl Into<String>,
    label: impl Into<String>,
    keycap: Option<&'static str>,
) -> El {
    let action = button::<S>(style, tone, glyph, label).key(key);
    if let Some(cap) = keycap {
        action.child(button_keycap(style.colors, tone, cap))
    } else {
        action
    }
}

#[cfg(test)]
mod tests {
    use rune::{Cx, El, Env, Runtime, col, row};

    use crate::icons;
    use crate::theme::{self, Pad, Space};

    use super::{Tone, button};

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "Rune view functions take the state by reference"
    )]
    fn row_of_buttons(_: &(), _cx: &mut Cx<()>) -> El {
        let style = theme::Style::new(theme::mocha(), theme::Theme::Dark);
        col().key("page").w(280.0).pad_x(Space::BLOCK).child(
            row().key("actions").w_full().gap_by(Space::GROUP).child(
                button::<()>(
                    style,
                    Tone::Primary,
                    &icons::CHECK,
                    "Save this very long label",
                )
                .key("save"),
            ),
        )
    }

    /// A label with nowhere left to go truncates inside its button instead of
    /// growing past it.
    #[test]
    fn a_long_label_stays_inside_its_button() {
        let mut rt = Runtime::new(
            (),
            row_of_buttons,
            (320.0, 568.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        let save = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("save"))
            .expect("button");
        let page = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("page"))
            .expect("page");
        assert!(
            save.rect[0] + save.rect[2] <= page.rect[0] + page.rect[2],
            "the button stays inside the page: {}",
            save.rect[0] + save.rect[2]
        );
        let label = rt
            .elements()
            .into_iter()
            .find(|element| {
                element.text.as_deref() == Some("Save this very long label")
            })
            .expect("label");
        assert!(
            label.truncate || label.text_cut,
            "the label gives way: {label:?}"
        );
    }
}
