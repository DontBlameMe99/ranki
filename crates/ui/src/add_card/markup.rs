//! Markup toolbar that wraps the selected field text in Anki markup.

use crate::components::Tip;
use ranki_model::{MathSyntax, NoteModel};
use rune::{Color, El, Icon, Span, Tx, el, rich, row, text};

use crate::{
    app::State as AppState,
    components, icons,
    theme::{self, Bordered, Edge, Palette, Rounding},
};

use super::color::color_buttons;
use super::link::link_button;
use super::media::upload_media;
use super::preview::update_preview;
use super::style as s;
use crate::theme::Pad;
use crate::theme::Space;

#[expect(clippy::too_many_arguments, reason = "field and markup pair")]
pub(super) fn wrap_markup(
    state: &mut AppState,
    index: usize,
    open: &str,
    close: &str,
) {
    if let Some(field) = state.add.fields.get_mut(index) {
        let (start, end) = field.range();
        let selected =
            field.text.get(start..end).unwrap_or_default().to_owned();
        field.insert(&format!("{open}{selected}{close}"));
        state.add.errors.clear();
        update_preview(state);
    }
}

/// Formatting buttons that wrap the current selection in Anki markup.
pub(super) fn toolbar(state: &AppState, colors: Palette, index: usize) -> El {
    let mut row_el = row()
        .pad_y(s::TOOLBAR_PAD_Y)
        .pad_x(s::TOOLBAR_PAD_X)
        .gap_by(s::TOOLBAR_GAP)
        .flex_wrap()
        .items_center()
        .fill(colors.mantle)
        .rim_on(Edge::Bottom, colors.surface0);
    let syntax = state.add.draft_syntax(state.options.math_syntax);
    let (math_open, math_close) = if syntax == MathSyntax::Typst {
        ("$", "$")
    } else {
        ("\\(", "\\)")
    };
    for (label, tip, open, close) in [
        ("B", "Bold", "<b>", "</b>"),
        ("I", "Italic", "<i>", "</i>"),
        ("U", "Underline", "<u>", "</u>"),
        ("Code", "Code block", "<pre><code>", "</code></pre>"),
        ("Math", "Inline math", math_open, math_close),
    ] {
        row_el = row_el.child(tool_button(
            label,
            tip,
            None,
            plain_shades(colors),
            None,
            move |s, _| {
                wrap_markup(s, index, open, close);
            },
        ));
    }
    row_el = row_el.children(color_buttons(colors, index));
    row_el = row_el.child(link_button(colors, index));
    row_el = row_el.child(tool_button(
        "Media",
        "Add media",
        Some((&icons::TOOL_MEDIA, 20.0)),
        plain_shades(colors),
        None,
        move |_s: &mut AppState, tx: &mut Tx| upload_media(index, tx),
    ));
    if state
        .models
        .get(state.add.model_index)
        .is_some_and(NoteModel::is_cloze)
        && !state
            .models
            .get(state.add.model_index)
            .is_some_and(NoteModel::is_image_occlusion)
    {
        row_el = row_el.child(el().grow(1.0)).child(cloze_button(
            colors,
            index,
            index == 0 && !theme::is_mobile_width(state.width),
        ));
    }
    row_el
}

/// The shades every plain toolbar button wears.
pub(super) fn plain_shades(colors: Palette) -> components::Shades {
    components::Shades {
        border: colors.surface0,
        fill: Color::TRANSPARENT,
        ink: colors.text,
        hover: theme::blend(colors.surface0, colors.surface1, 0.5),
        press: colors.surface1,
        focus: colors.mauve,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "one button's visual and handler"
)]
pub(super) fn tool_button(
    label: &str,
    tip: impl Into<String>,
    glyph: Option<(&'static Icon, f32)>,
    shades: components::Shades,
    trailing: Option<El>,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let content = match label {
        "I" => text(label.to_owned())
            .font(s::toolbar_button().italic())
            .color(shades.ink),
        "U" => rich(
            label.to_owned(),
            vec![Span::new(0, label.len()).underline(shades.ink)],
        )
        .font(s::toolbar_button())
        .color(shades.ink),
        "Code" => text("</>".to_owned())
            .font(s::toolbar_button())
            .color(shades.ink),
        "Math" => text("Σ".to_owned())
            .font(s::toolbar_button())
            .color(shades.ink),
        _ => glyph.map_or_else(
            || {
                text(label.to_owned())
                    .font(s::toolbar_button())
                    .color(shades.ink)
            },
            |(icon, size)| components::icon(icon, size, shades.ink),
        ),
    };
    components::pressable(
        shades,
        row()
            .min_w(s::TOOLBAR_BUTTON_H)
            .min_h(s::TOOLBAR_BUTTON_H)
            .pad_x(Space::RELATED)
            .rounded(Rounding::Control)
            .rim(shades.border)
            .fill(shades.fill)
            .color(shades.ink)
            .items_center()
            .justify_center()
            .gap_by(Space::GROUP)
            .tip(tip.into())
            .on_press_tx(on_press)
            .child(content)
            .children(trailing),
    )
}

fn cloze_button(colors: Palette, index: usize, hints: bool) -> El {
    tool_button(
        "Cloze",
        "Wrap the selected text as cloze blank 1 ({{c1::text}}).",
        None,
        components::Shades {
            border: colors.mauve,
            fill: colors.mauve,
            ink: colors.crust,
            hover: colors.mauve,
            press: colors.mauve,
            focus: colors.crust,
        },
        hints.then(|| accent_keycap(colors, "Ctrl+Shift+C")),
        move |s: &mut AppState, _tx: &mut Tx| {
            wrap_markup(s, index, "{{c1::", "}}");
        },
    )
}

pub(super) fn accent_keycap(colors: Palette, label: impl Into<String>) -> El {
    row()
        .pad_x(Space::GROUP)
        .pad_y(Space::INLINE)
        .rounded(Rounding::Chip)
        .fill(theme::alpha(colors.crust, 0.18))
        .color(colors.crust)
        .child(text(label.into()).font(s::keycap()).color(colors.crust))
}
