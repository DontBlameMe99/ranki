use rune::{El, Key, KeyEvent, TextStyle, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components::{self, BuildButton as _},
    icons,
    theme::{self, Bordered, Palette, Rounding},
};

use super::markup::tool_button;
use super::overlay;
use super::preview::update_preview;
use crate::theme::Pad;
use crate::theme::Space;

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
        let (x, top) = overlay::place(
            anchor,
            self.state.add.link_popup_h,
            overlay::PlacementBounds {
                window_width: self.state.width,
                bottom: self.bottom,
            },
        );
        components::popup(
            colors,
            "add-link-popup",
            components::PopupPlacement::new(x, top, overlay::WIDTH),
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
                        .app("Add link")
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
