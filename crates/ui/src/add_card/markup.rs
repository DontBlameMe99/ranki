use crate::components::Tip;
use ranki_model::{MathSyntax, NoteModel};
use rune::{Color, El, Icon, Span, Tx, el, rich, row, text};

use crate::{
    app::State as AppState,
    components, icons,
    theme::{self, Bordered, Edge, Palette, Rounding},
};

use super::color::{ColorTarget, color_buttons};
use super::link::link_button;
use super::media::upload_media;
use super::preview::update_preview;
use super::style as s;
use crate::theme::Pad;
use crate::theme::Space;
#[derive(Clone, Copy)]
pub(super) enum Markup<'a> {
    Bold,
    Italic,
    Underline,
    Code,
    Math(MathSyntax),
    Cloze,
    Color { target: ColorTarget, value: &'a str },
}

impl Markup<'_> {
    fn tags(self) -> (String, &'static str) {
        match self {
            Self::Bold => (String::from("<b>"), "</b>"),
            Self::Italic => (String::from("<i>"), "</i>"),
            Self::Underline => (String::from("<u>"), "</u>"),
            Self::Code => (String::from("<pre><code>"), "</code></pre>"),
            Self::Math(MathSyntax::Typst) => (String::from("$"), "$"),
            Self::Math(MathSyntax::Latex) => (String::from("\\("), "\\)"),
            Self::Cloze => (String::from("{{c1::"), "}}"),
            Self::Color { target, value } => (
                format!("<span style=\"{}: {value}\">", target.property()),
                "</span>",
            ),
        }
    }
}

impl AppState {
    pub(super) fn wrap_markup(&mut self, index: usize, markup: Markup<'_>) {
        if let Some(field) = self.add.fields.get_mut(index) {
            let (open, close) = markup.tags();
            let (start, end) = field.range();
            let selected =
                field.text.get(start..end).unwrap_or_default().to_owned();
            field.insert(&format!("{open}{selected}{close}"));
            self.add.errors.clear();
            update_preview(self);
        }
    }
}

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
    for (label, markup) in [
        ("B", Markup::Bold),
        ("I", Markup::Italic),
        ("U", Markup::Underline),
        ("Code", Markup::Code),
        ("Math", Markup::Math(syntax)),
    ] {
        row_el = row_el.child(tool_button(
            colors,
            label,
            move |s: &mut AppState, _tx: &mut Tx| {
                s.wrap_markup(index, markup);
            },
        ));
    }
    row_el = row_el.children(color_buttons(colors, index));
    row_el = row_el.child(link_button(colors, index));
    row_el = row_el.child(tool_button(
        colors,
        "Media",
        move |_s: &mut AppState, tx: &mut Tx| {
            upload_media(index, tx);
        },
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

fn tool_tip(label: &str) -> &'static str {
    match label {
        "B" => "Bold",
        "I" => "Italic",
        "U" => "Underline",
        "Code" => "Code block",
        "Math" => "Inline math",
        "Media" => "Add media",
        "Cloze" => "Wrap the selected text as cloze blank 1 ({{c1::text}}).",
        "Link" => "Add link",
        "Text color" => "Text color",
        "Background" => "Background color",
        _ => "",
    }
}

fn tool_glyph(label: &str) -> Option<(&'static Icon, f32)> {
    match label {
        "Media" => Some((&icons::TOOL_MEDIA, 20.0)),
        "Link" => Some((&icons::LINK, 16.0)),
        "Text color" => Some((&icons::TEXT_COLOR, 16.0)),
        "Background" => Some((&icons::HIGHLIGHT, 16.0)),
        _ => None,
    }
}

pub(super) fn toolbar_content(colors: Palette, label: &str) -> El {
    let ink = colors.text;
    match label {
        "I" => text(label.to_owned())
            .font(s::toolbar_button().italic())
            .color(ink),
        "U" => rich(
            label.to_owned(),
            vec![Span::new(0, label.len()).underline(ink)],
        )
        .font(s::toolbar_button())
        .color(ink),
        "Code" => text("</>".to_owned()).font(s::toolbar_button()).color(ink),
        "Math" => text("Σ".to_owned()).font(s::toolbar_button()).color(ink),
        _ => tool_glyph(label).map_or_else(
            || text(label.to_owned()).font(s::toolbar_button()).color(ink),
            |(icon, size)| components::icon(icon, size, ink),
        ),
    }
}

pub(super) fn tool_button(
    colors: Palette,
    label: &str,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let shades = plain_shades(colors);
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
            .tip(tool_tip(label).to_owned())
            .on_press_tx(on_press)
            .child(toolbar_content(colors, label)),
    )
}

fn cloze_button(colors: Palette, index: usize, hints: bool) -> El {
    let shades = components::Shades {
        border: colors.mauve,
        fill: colors.mauve,
        ink: colors.crust,
        hover: colors.mauve,
        press: colors.mauve,
        focus: colors.crust,
    };
    let content = toolbar_content(colors, "Cloze")
        .children(hints.then(|| accent_keycap(colors, "Ctrl+Shift+C")));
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
            .tip(tool_tip("Cloze").to_owned())
            .on_press_tx(move |s: &mut AppState, _tx: &mut Tx| {
                s.wrap_markup(index, Markup::Cloze);
            })
            .child(content),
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
