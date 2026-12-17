use crate::components::Tip;
use rune::{Cursor, El, Key, KeyEvent, TextStyle, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components::{self, BuildButton as _},
    icons,
    theme::{self, Bordered, Edge, Palette, Rounding},
};

use super::markup::{Markup, tool_button};
use super::overlay;
use crate::theme::Pad;
use crate::theme::Space;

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
        Some(
            ColorPopup {
                state: self,
                kit,
                target,
                index,
                bottom,
            }
            .build(),
        )
    }
}

struct ColorPopup<'a> {
    state: &'a AppState,
    kit: &'a kit::Kit,
    target: ColorTarget,
    index: usize,
    bottom: f32,
}

fn swatches_row(
    popup: &ColorPopup<'_>,
    theme: theme::Theme,
    colors: Palette,
) -> El {
    let target = popup.target;
    let mut grid = row().flex_wrap().gap_by(Space::INLINE);
    for (number, swatch) in theme::card_colors(theme).iter().enumerate() {
        let name = swatch.name;
        let hex = swatch.hex;
        let value = hex.to_owned();
        let tip = swatch_help(name, hex, target);
        let preview = row()
            .size(30.0, 30.0)
            .rounded(Rounding::Chip)
            .rim(theme::alpha(colors.text, 0.16))
            .fill(swatch.color.unwrap_or(colors.base));
        grid = grid.child(
            col()
                .key(format!("add-color-{number}"))
                .w(60.0)
                .gap_by(Space::INLINE)
                .items_center()
                .role("button")
                .label(name)
                .tip(tip)
                .cursor(Cursor::Pointer)
                .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                    s.apply_color(&value);
                    tx.instant();
                })
                .child(preview)
                .child(
                    text(name)
                        .font(TextStyle::new(10.0, 400.0))
                        .color(colors.subtext),
                ),
        );
    }
    grid
}

impl ColorPopup<'_> {
    fn build(&self) -> El {
        let colors = self.state.colors();
        let theme = self.state.theme();
        let grid = self.swatches(theme, colors);
        let anchor = self
            .state
            .add
            .color_anchors
            .get(self.target.anchor(self.index))
            .copied()
            .unwrap_or_default();
        let (x, top) = overlay::place(
            anchor,
            self.state.add.color_popup_h,
            overlay::PlacementBounds {
                window_width: self.state.width,
                bottom: self.bottom,
            },
        );
        let input = self.input_row(colors);
        components::popup(
            colors,
            "add-color-popup",
            components::PopupPlacement::new(x, top, overlay::WIDTH),
        )
        .on_layout_tx(|s: &mut AppState, rect, _| {
            s.add.color_popup_h = rect[3];
        })
        .pad(Space::RELATED)
        .gap_by(Space::GROUP)
        .rounded(Rounding::Panel)
        .shadow(4.0, 16.0, colors.crust)
        .child(
            text(self.target.label())
                .font(TextStyle::new(13.0, 600.0))
                .color(colors.text),
        )
        .child(grid)
        .child(input)
    }

    fn swatches(&self, theme: theme::Theme, colors: Palette) -> El {
        swatches_row(self, theme, colors)
    }

    fn input_row(&self, colors: Palette) -> El {
        let style = theme::Style::new(colors, self.state.theme());
        row()
            .w_full()
            .min_w(0.0)
            .pad_t(Space::GROUP)
            .gap_by(Space::INLINE)
            .items_center()
            .rim_on(Edge::Top, colors.surface1)
            .child(
                kit::TextInput::new(&self.state.add.color_hex)
                    .width(None)
                    .placeholder("#cba6f7")
                    .label("Hex color")
                    .on_edit(|s: &mut AppState| &mut s.add.color_hex)
                    .on_key(
                        move |s: &mut AppState,
                              event: &KeyEvent,
                              tx: &mut Tx| {
                            s.hex_key(event, tx)
                        },
                    )
                    .build(self.kit)
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(
                components::Button::new(
                    style,
                    components::Tone::Primary,
                    &icons::CHECK,
                )
                .app("Apply")
                .h(theme::BUTTON_HEIGHT)
                .pad_x(Space::RELATED)
                .rounded(Rounding::Control)
                .on_press_tx(
                    move |s: &mut AppState, tx: &mut Tx| {
                        s.apply_hex_color(tx);
                    },
                ),
            )
    }
}
