//! Markup links: the dialog that wraps text in an anchor, and the anchor it
//! writes.

use rune::{El, Key, KeyEvent, TextStyle, Tx, row, text};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components, icons,
    theme::{self, Bordered, Palette, Rounding},
};

use super::markup::{plain_shades, tool_button};
use super::overlay;
use super::preview::update_preview;
use crate::theme::Pad;
use crate::theme::Space;

/// The toolbar button that opens the link dialog for one field.
pub(super) fn link_button(colors: Palette, index: usize) -> El {
    tool_button(
        "Link",
        "Add link",
        Some((&icons::LINK, 16.0)),
        plain_shades(colors),
        None,
        move |s: &mut AppState, tx: &mut Tx| {
            s.add.link_picker = Some(index);
            s.add.link_name.replace_text(selected(s, index));
            s.add.link_dest.replace_text(String::new());
            tx.focus_when_shown("add-link-dest", false);
            tx.instant();
        },
    )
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

/// The field's selected text, which becomes the link's name.
fn selected(state: &AppState, index: usize) -> String {
    let Some(field) = state.add.fields.get(index) else {
        return String::new();
    };
    let (start, end) = field.range();
    field.text.get(start..end).unwrap_or_default().to_owned()
}

/// Wraps the selection, or inserts the anchor, in field `index`, and hands the
/// caret back to that field.
pub(super) fn apply_link(state: &mut AppState, index: usize, tx: &mut Tx) {
    let entered = state.add.link_dest.text.trim();
    if entered.is_empty() {
        return;
    }
    let destination = with_scheme(entered);
    let name = state.add.link_name.text.trim().to_owned();
    let label = if name.is_empty() {
        destination.clone()
    } else {
        name
    };
    if let Some(field) = state.add.fields.get_mut(index) {
        field.insert(&format!("<a href=\"{destination}\">{label}</a>"));
        state.add.errors.clear();
        update_preview(state);
    }
    state.add.link_picker = None;
    tx.focus(format!("add-field-{index}"), false);
}

/// The address as the anchor stores it: a bare domain gets `https://`, so it
/// is a link rather than a relative path.
fn with_scheme(destination: &str) -> String {
    if destination.contains("://")
        || destination.to_ascii_lowercase().starts_with("mailto:")
    {
        destination.to_owned()
    } else {
        format!("https://{destination}")
    }
}

/// The name and destination fields, and the button that writes the anchor.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "the dialog takes the form state and the spot it opens at"
)]
pub(super) fn link_popup(
    state: &AppState,
    kit: &kit::Kit,
    index: usize,
    bottom: f32,
) -> El {
    let colors = state.colors();
    let style = theme::Style::new(colors, state.theme());
    let anchor = state
        .add
        .link_anchors
        .get(index)
        .copied()
        .unwrap_or_default();
    let (x, top) =
        overlay::place(anchor, state.add.link_popup_h, state.width, bottom);
    let enter = move |s: &mut AppState, event: &KeyEvent, tx: &mut Tx| {
        if matches!(event.key, Key::Enter) {
            apply_link(s, index, tx);
            tx.instant();
            true
        } else {
            false
        }
    };
    components::popup(colors, "add-link-popup", x, top, overlay::WIDTH)
        .on_layout_tx(|s: &mut AppState, rect, _| {
            s.add.link_popup_h = rect[3];
        })
        .pad(Space::RELATED)
        .gap_by(Space::GROUP)
        .rounded(Rounding::Panel)
        .shadow(4.0, 16.0, colors.crust)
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
            kit::TextInput::new(&state.add.link_name)
                .width(None)
                .placeholder("Link text")
                .label("Link text")
                .on_edit(|s: &mut AppState| &mut s.add.link_name)
                .on_key(enter)
                .build(kit)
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
            kit::TextInput::new(&state.add.link_dest)
                .width(None)
                .placeholder("https://example.com")
                .label("Link destination")
                .on_edit(|s: &mut AppState| &mut s.add.link_dest)
                .on_key(enter)
                .build(kit)
                .key("add-link-dest")
                .w_full()
                .min_w(0.0),
        )
        .child(
            row().w_full().justify_end().child(
                components::button(
                    style,
                    components::Tone::Primary,
                    &icons::CHECK,
                    "Add link",
                )
                .h(theme::COMPACT_BUTTON_HEIGHT)
                .pad_x(Space::RELATED)
                .rounded(Rounding::Control)
                .on_press_tx(
                    move |s: &mut AppState, tx: &mut Tx| {
                        apply_link(s, index, tx);
                        tx.instant();
                    },
                ),
            ),
        )
}
