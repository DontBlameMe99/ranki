//! Markup toolbar that wraps the selected field text in Anki markup.

use ranki_model::{MathSyntax, NoteModel};
use rune::{Color, El, Icon, Span, Tx, el, rich, row, text};

use crate::{
    app::State as AppState,
    components, icons,
    theme::{self, Palette},
};

use super::occlusion::upload_image;
use super::preview::update_preview;
use super::style as s;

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
        .py(s::TOOLBAR_PAD_Y)
        .px(s::TOOLBAR_PAD_X)
        .gap(s::TOOLBAR_GAP)
        .flex_wrap()
        .items_center()
        .fill(colors.mantle)
        .border_sides([0.0, 0.0, 1.0, 0.0], colors.surface0);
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
        row_el =
            row_el.child(tool_button(colors, label, tip, None, move |s, _| {
                wrap_markup(s, index, open, close);
            }));
    }
    row_el = row_el.child(tool_button(
        colors,
        "Image",
        "Insert image",
        Some((&icons::TOOL_IMAGE, 20.0)),
        move |s: &mut AppState, tx: &mut Tx| upload_image(s, index, tx, false),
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
        row_el = row_el
            .child(el().grow(1.0))
            .child(cloze_button(colors, index));
    }
    row_el
}

#[expect(
    clippy::too_many_arguments,
    reason = "one button's visual and handler"
)]
pub(super) fn tool_button(
    colors: Palette,
    label: &str,
    tip: impl Into<String>,
    glyph: Option<(&'static Icon, f32)>,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let content = match label {
        "I" => text(label.to_owned())
            .font(s::toolbar_button().italic())
            .color(colors.text),
        "U" => rich(
            label.to_owned(),
            vec![Span::new(0, label.len()).underline(colors.text)],
        )
        .font(s::toolbar_button())
        .color(colors.text),
        "Code" => text("</>".to_owned())
            .font(s::toolbar_button())
            .color(colors.text),
        "Math" => text("Σ".to_owned())
            .font(s::toolbar_button())
            .color(colors.text),
        _ => glyph.map_or_else(
            || {
                text(label.to_owned())
                    .font(s::toolbar_button())
                    .color(colors.text)
            },
            |(icon, size)| components::icon(icon, size, colors.text),
        ),
    };
    components::interaction(
        components::Shades {
            border: colors.surface0,
            fill: Color::TRANSPARENT,
            ink: colors.text,
            hover: theme::blend(colors.surface0, colors.surface1, 0.5),
            press: colors.surface1,
            focus: colors.mauve,
        },
        row()
            .min_w(s::TOOLBAR_BUTTON_H)
            .min_h(s::TOOLBAR_BUTTON_H)
            .px(10.0)
            .radius(s::TOOLBAR_RADIUS)
            .border(1.0, colors.surface0)
            .fill(Color::TRANSPARENT)
            .color(colors.text)
            .items_center()
            .justify_center()
            .gap(6.0)
            .help(tip.into())
            .on_press_tx(on_press)
            .child(content),
    )
}

fn cloze_button(colors: Palette, index: usize) -> El {
    components::interaction(
        components::Shades {
            border: colors.mauve,
            fill: colors.mauve,
            ink: colors.crust,
            hover: colors.mauve,
            press: colors.mauve,
            focus: colors.crust,
        },
        row()
            .min_w(s::TOOLBAR_BUTTON_H)
            .min_h(s::TOOLBAR_BUTTON_H)
            .px(10.0)
            .radius(s::TOOLBAR_RADIUS)
            .border(1.0, colors.mauve)
            .fill(colors.mauve)
            .color(colors.crust)
            .items_center()
            .justify_center()
            .gap(6.0)
            .help("Cloze")
            .cursor(rune::Cursor::Pointer)
            .on_press_tx(move |s: &mut AppState, _tx: &mut Tx| {
                wrap_markup(s, index, "{{c1::", "}}");
            })
            .child(text("Cloze").font(s::toolbar_button()).color(colors.crust))
            .child(
                row()
                    .px(8.0)
                    .py(3.0)
                    .radius(6.0)
                    .fill(colors.surface0)
                    .child(
                        text("Ctrl+Shift+C")
                            .font(s::keycap())
                            .color(colors.subtext),
                    ),
            ),
    )
}

pub(super) fn accent_keycap(colors: Palette, label: impl Into<String>) -> El {
    row()
        .px(8.0)
        .py(3.0)
        .radius(6.0)
        .fill(theme::alpha(colors.crust, 0.18))
        .color(colors.crust)
        .child(text(label.into()).font(s::keycap()).color(colors.crust))
}
