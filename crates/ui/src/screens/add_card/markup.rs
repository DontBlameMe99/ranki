use crate::components::Tip;
use ranki_model::media::{import_media, media_extensions, media_field};
use ranki_model::{MathSyntax, NoteModel};
use rune::{
    Color, Cursor, El, FileDialogOptions, Icon, Key, KeyEvent, Span, TextStyle,
    Tx, col, el, rich, row, text,
};
use rune_kit as kit;

use crate::{
    app::{State as AppState, ToastKind},
    components::{self},
    icons,
    theme::{self, Bordered, Edge, Palette, Rounding},
};

use super::preview::update_preview;
use super::style as s;
use crate::theme::{Pad, Space};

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorTarget {
    Text,
    Background,
}

impl ColorTarget {
    pub(super) const fn property(self) -> &'static str {
        match self {
            Self::Text => "color",
            Self::Background => "background-color",
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Text => "Text color",
            Self::Background => "Background color",
        }
    }

    const fn slot(self) -> usize {
        match self {
            Self::Text => 0,
            Self::Background => 1,
        }
    }

    const fn anchor(self, field: usize) -> usize {
        field.saturating_mul(2).saturating_add(self.slot())
    }
}

pub(super) fn color_buttons(colors: Palette, index: usize) -> Vec<El> {
    [
        ("Text color", ColorTarget::Text),
        ("Background", ColorTarget::Background),
    ]
    .into_iter()
    .map(|(label, target)| {
        tool_button(colors, label, move |s: &mut AppState, tx: &mut Tx| {
            s.add.color_picker = Some((target, index));
            s.add.color_hex.replace_text(String::new());
            tx.instant();
        })
        .on_layout_tx(move |s: &mut AppState, rect, _| {
            set_color_anchor(s, target.anchor(index), rect);
        })
    })
    .collect()
}

fn set_color_anchor(state: &mut AppState, key: usize, rect: [f32; 4]) {
    let anchors = &mut state.add.color_anchors;
    if anchors.len() <= key {
        anchors.resize(key.saturating_add(1), [0.0; 4]);
    }
    if let Some(anchor) = anchors.get_mut(key) {
        *anchor = rect;
    }
}

fn swatch_help(name: &str, hex: &str, target: ColorTarget) -> String {
    let what = match target {
        ColorTarget::Text => "the text color",
        ColorTarget::Background => "the background color",
    };
    if hex == "inherit" {
        return format!("Default: clears {what} on the selection.");
    }
    format!("Use {name} ({hex}) as {what} on the selection.")
}

impl AppState {
    pub(super) fn apply_color(&mut self, value: &str) {
        let Some((target, index)) = self.add.color_picker else {
            return;
        };
        let trimmed = value.trim();
        let value = if trimmed.starts_with('#')
            || theme::parse_hex_color(trimmed).is_none()
        {
            trimmed.to_owned()
        } else {
            format!("#{trimmed}")
        };
        self.wrap_markup(
            index,
            Markup::Color {
                target,
                value: &value,
            },
        );
        self.add.color_picker = None;
    }

    fn apply_hex_color(&mut self, tx: &mut Tx) {
        if self.add.color_picker.is_none() {
            return;
        }
        let value = self.add.color_hex.text.clone();
        if theme::parse_hex_color(&value).is_some() {
            self.apply_color(&value);
            tx.instant();
        }
    }

    fn hex_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if matches!(event.key, Key::Enter) {
            self.apply_hex_color(tx);
            true
        } else {
            false
        }
    }

    pub(super) fn color_popup(
        &self,
        kit: &kit::Kit,
        bottom: f32,
    ) -> Option<El> {
        let (target, index) = self.add.color_picker?;
        let colors = self.colors();
        let theme = self.theme();
        let grid = Self::color_swatches(target, theme, colors);
        let anchor = self
            .add
            .color_anchors
            .get(target.anchor(index))
            .copied()
            .unwrap_or_default();
        let (x, top) = place(
            anchor,
            self.add.color_popup_h,
            PlacementBounds {
                window_width: self.width,
                bottom,
            },
        );
        let input = self.ui_color_input_row(kit, colors);
        Some(
            components::popup(
                colors,
                "add-color-popup",
                components::PopupPlacement::new(x, top, WIDTH),
            )
            .on_layout_tx(|s: &mut Self, rect, _| {
                s.add.color_popup_h = rect[3];
            })
            .pad(Space::RELATED)
            .gap_by(Space::GROUP)
            .rounded(Rounding::Panel)
            .shadow(4.0, 16.0, colors.crust)
            .child(
                text(target.label())
                    .font(TextStyle::new(13.0, 600.0))
                    .color(colors.text),
            )
            .child(grid)
            .child(input),
        )
    }

    fn color_swatches(
        target: ColorTarget,
        theme: theme::Theme,
        colors: Palette,
    ) -> El {
        let mut grid = row().flex_wrap().gap_by(Space::INLINE);
        for (number, swatch) in theme::card_colors(theme).iter().enumerate() {
            grid = grid.child(Self::swatch_cell(
                colors,
                (target, number),
                *swatch,
            ));
        }
        grid
    }

    fn swatch_cell(
        colors: Palette,
        slot: (ColorTarget, usize),
        swatch: theme::ColorSwatch,
    ) -> El {
        let (target, number) = slot;
        let name = swatch.name;
        let hex = swatch.hex;
        let value = hex.to_owned();
        let tip = swatch_help(name, hex, target);
        let preview = row()
            .size(30.0, 30.0)
            .rounded(Rounding::Chip)
            .rim(theme::alpha(colors.text, 0.16))
            .fill(swatch.color.unwrap_or(colors.base));
        col()
            .key(format!("add-color-{number}"))
            .w(60.0)
            .gap_by(Space::INLINE)
            .items_center()
            .role("button")
            .label(name)
            .tip(tip)
            .cursor(Cursor::Pointer)
            .on_press_tx(move |s: &mut Self, tx: &mut Tx| {
                s.apply_color(&value);
                tx.instant();
            })
            .child(preview)
            .child(
                text(name)
                    .font(TextStyle::new(10.0, 400.0))
                    .color(colors.subtext),
            )
    }

    fn ui_color_input_row(&self, kit: &kit::Kit, colors: Palette) -> El {
        let style = theme::Style::new(colors, self.theme());
        row()
            .w_full()
            .min_w(0.0)
            .pad_t(Space::GROUP)
            .gap_by(Space::INLINE)
            .items_center()
            .rim_on(Edge::Top, colors.surface1)
            .child(
                kit::TextInput::new(&self.add.color_hex)
                    .width(None)
                    .placeholder("#cba6f7")
                    .label("Hex color")
                    .on_edit(|s: &mut Self| &mut s.add.color_hex)
                    .on_key(
                        move |s: &mut Self, event: &KeyEvent, tx: &mut Tx| {
                            s.hex_key(event, tx)
                        },
                    )
                    .build(kit)
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(
                components::Button::new(
                    style,
                    components::Tone::Primary,
                    &icons::CHECK,
                )
                .build::<Self>("Apply")
                .h(theme::BUTTON_HEIGHT)
                .pad_x(Space::RELATED)
                .rounded(Rounding::Control)
                .on_press_tx(
                    move |s: &mut Self, tx: &mut Tx| {
                        s.apply_hex_color(tx);
                    },
                ),
            )
    }
}

pub(super) fn link_button(colors: Palette, index: usize) -> El {
    tool_button(colors, "Link", move |s: &mut AppState, tx: &mut Tx| {
        s.add.link_picker = Some(index);
        s.add.link_name.replace_text(selected(s, index));
        s.add.link_dest.replace_text(String::new());
        tx.focus_when_shown("add-link-dest", false);
        tx.instant();
    })
    .on_layout_tx(move |s: &mut AppState, rect, _| {
        let anchors = &mut s.add.link_anchors;
        if anchors.len() <= index {
            anchors.resize(index.saturating_add(1), [0.0; 4]);
        }
        if let Some(anchor) = anchors.get_mut(index) {
            *anchor = rect;
        }
    })
}

fn selected(state: &AppState, index: usize) -> String {
    let Some(field) = state.add.fields.get(index) else {
        return String::new();
    };
    let (start, end) = field.range();
    field.text.get(start..end).unwrap_or_default().to_owned()
}

impl AppState {
    fn apply_link(&mut self, index: usize, tx: &mut Tx) {
        let entered = self.add.link_dest.text.trim();
        if entered.is_empty() {
            return;
        }
        let destination = with_scheme(entered);
        let name = self.add.link_name.text.trim().to_owned();
        let label = if name.is_empty() {
            destination.clone()
        } else {
            name
        };
        if let Some(field) = self.add.fields.get_mut(index) {
            field.insert(&format!("<a href=\"{destination}\">{label}</a>"));
            self.add.errors.clear();
            update_preview(self);
        }
        self.add.link_picker = None;
        tx.focus(format!("add-field-{index}"), false);
    }

    fn link_enter(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if !matches!(event.key, Key::Enter) {
            return false;
        }
        let Some(index) = self.add.link_picker else {
            return false;
        };
        self.apply_link(index, tx);
        tx.instant();
        true
    }
}

fn with_scheme(destination: &str) -> String {
    if destination.contains("://")
        || destination.to_ascii_lowercase().starts_with("mailto:")
    {
        destination.to_owned()
    } else {
        format!("https://{destination}")
    }
}

pub(super) fn link_popup(
    state: &AppState,
    kit: &kit::Kit,
    bottom: f32,
) -> Option<El> {
    let index = state.add.link_picker?;
    Some(
        LinkPopup {
            state,
            kit,
            index,
            bottom,
        }
        .build(),
    )
}

struct LinkPopup<'a> {
    state: &'a AppState,
    kit: &'a kit::Kit,
    index: usize,
    bottom: f32,
}

impl LinkPopup<'_> {
    fn build(&self) -> El {
        let colors = self.state.colors();
        let anchor = self
            .state
            .add
            .link_anchors
            .get(self.index)
            .copied()
            .unwrap_or_default();
        let (x, top) = place(
            anchor,
            self.state.add.link_popup_h,
            PlacementBounds {
                window_width: self.state.width,
                bottom: self.bottom,
            },
        );
        components::popup(
            colors,
            "add-link-popup",
            components::PopupPlacement::new(x, top, WIDTH),
        )
        .on_layout_tx(|s: &mut AppState, rect, _| {
            s.add.link_popup_h = rect[3];
        })
        .pad(Space::RELATED)
        .gap_by(Space::GROUP)
        .rounded(Rounding::Panel)
        .shadow(4.0, 16.0, colors.crust)
        .child(self.content(colors))
    }

    fn content(&self, colors: Palette) -> El {
        let style = theme::Style::new(colors, self.state.theme());
        let index = self.index;
        let enter = move |s: &mut AppState, event: &KeyEvent, tx: &mut Tx| {
            s.link_enter(event, tx)
        };
        col().w_full().gap_by(Space::GROUP).child(
            col()
                .w_full()
                .min_w(0.0)
                .gap_by(Space::GROUP)
                .child(
                    text("Link")
                        .font(TextStyle::new(13.0, 600.0))
                        .color(colors.text),
                )
                .child(
                    text("Text")
                        .font(TextStyle::new(10.0, 400.0))
                        .color(colors.subtext),
                )
                .child(
                    kit::TextInput::new(&self.state.add.link_name)
                        .width(None)
                        .placeholder("Link text")
                        .label("Link text")
                        .on_edit(|s: &mut AppState| &mut s.add.link_name)
                        .on_key(enter)
                        .build(self.kit)
                        .key("add-link-name")
                        .w_full()
                        .min_w(0.0),
                )
                .child(
                    text("Destination")
                        .font(TextStyle::new(10.0, 400.0))
                        .color(colors.subtext),
                )
                .child(
                    kit::TextInput::new(&self.state.add.link_dest)
                        .width(None)
                        .placeholder("https://example.com")
                        .label("Link destination")
                        .on_edit(|s: &mut AppState| &mut s.add.link_dest)
                        .on_key(enter)
                        .build(self.kit)
                        .key("add-link-dest")
                        .w_full()
                        .min_w(0.0),
                )
                .child(
                    row().w_full().justify_end().child(
                        components::Button::new(
                            style,
                            components::Tone::Primary,
                            &icons::CHECK,
                        )
                        .build::<AppState>("Add link")
                        .h(theme::BUTTON_HEIGHT)
                        .pad_x(Space::RELATED)
                        .rounded(Rounding::Control)
                        .on_press_tx(
                            move |s: &mut AppState, tx: &mut Tx| {
                                s.apply_link(index, tx);
                                tx.instant();
                            },
                        ),
                    ),
                ),
        )
    }
}

pub(super) fn upload_media(index: usize, tx: &mut Tx) {
    let extensions = media_extensions();
    let options = FileDialogOptions {
        title: "Add media".to_owned(),
        ..FileDialogOptions::default()
    }
    .filter("Images and sounds", &extensions);
    tx.open_file(options, move |s: &mut AppState, result, _tx| {
        let Some(path) = result.ok().flatten() else {
            return;
        };
        let media_dir = s.options.paths.media_dir.clone();
        match import_media(&path, &media_dir) {
            Ok(name) => {
                let markup = media_field(&name);
                s.add.insert_field(index, &markup);
                update_preview(s);
            }
            Err(error) => {
                s.toast(
                    ToastKind::Error,
                    format!("Could not add media: {error}"),
                );
            }
        }
    });
}

pub(super) const WIDTH: f32 = 300.0;

#[derive(Clone, Copy)]
pub(super) struct PlacementBounds {
    pub(super) window_width: f32,
    pub(super) bottom: f32,
}

pub(super) fn place(
    anchor: [f32; 4],
    height: f32,
    bounds: PlacementBounds,
) -> (f32, f32) {
    let [x, y, _width, h] = anchor;
    let left = x.min(bounds.window_width - WIDTH).max(0.0);
    let below = y + h;
    let top = if below + height <= bounds.bottom {
        below
    } else {
        (y - height).max(0.0)
    };
    (left, top)
}
