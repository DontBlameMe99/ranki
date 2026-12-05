//! Tags: chips, the tag entry field, and its suggestion popup.

use crate::components::Tip;
use rune::{Color, El, Key, KeyEvent, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components,
    theme::{self, Bordered, Palette},
};

use super::save::validation;
use super::style as s;
use crate::theme::Pad;
use crate::theme::Space;

const TAG_LIMIT: usize = 6;

/// Moves completed words out of the tag field and into chips.
pub(super) fn sync_tags(state: &mut AppState) {
    components::tags::sync(&mut state.add.tags, &mut state.add.tag_chips);
    state.add.tag_suggestion = 0;
    state.add.tag_suggestions_dismissed = false;
}

pub(super) fn tag_suggestions(state: &AppState) -> Vec<String> {
    let query = state.add.tags.text.trim().to_lowercase();
    if query.is_empty() || state.add.tag_suggestions_dismissed {
        return Vec::new();
    }
    state
        .add
        .known_tags
        .iter()
        .filter(|tag| !state.add.tag_chips.iter().any(|chip| chip == *tag))
        .filter(|tag| tag.to_lowercase().contains(&query))
        .take(TAG_LIMIT)
        .cloned()
        .collect()
}

pub(super) fn choose_tag(state: &mut AppState, index: usize) {
    if let Some(tag) = tag_suggestions(state).get(index).cloned() {
        if !state.add.tag_chips.contains(&tag) {
            state.add.tag_chips.push(tag);
        }
        state.add.tags.replace_text(String::new());
        state.add.tag_suggestion = 0;
        state.add.tag_suggestions_dismissed = true;
    }
}

#[expect(clippy::wildcard_enum_match_arm, reason = "Key is non_exhaustive")]
pub(super) fn tag_key(state: &mut AppState, event: &KeyEvent) -> bool {
    let count = tag_suggestions(state).len();
    match event.key {
        Key::Down if count > 0 => {
            state.add.tag_suggestions_dismissed = false;
            state.add.tag_suggestion = state
                .add
                .tag_suggestion
                .saturating_add(1)
                .min(count.saturating_sub(1));
            true
        }
        Key::Up if count > 0 => {
            state.add.tag_suggestions_dismissed = false;
            state.add.tag_suggestion =
                state.add.tag_suggestion.saturating_sub(1);
            true
        }
        Key::Enter => {
            let index = state.add.tag_suggestion.min(count.saturating_sub(1));
            choose_tag(state, index);
            count > 0
        }
        Key::Backspace => {
            components::tags::pop(&state.add.tags, &mut state.add.tag_chips)
        }
        Key::Escape => {
            state.add.tag_suggestions_dismissed = true;
            true
        }
        _ => false,
    }
}

/// Tag chips and the entry field.
pub(super) fn tags_group(
    state: &AppState,
    kit: &kit::Kit,
    colors: Palette,
) -> El {
    let add = &state.add;
    let entry = col()
        .key("add-tags-input")
        .on_layout_tx(|s: &mut AppState, rect, _| {
            s.add.tag_anchor = rect;
        })
        .grow(1.0)
        .min_w(components::tags::INPUT_MIN_W)
        .child(
            kit::TextInput::new(&add.tags)
                .plain()
                .width(None)
                .text_style(s::font(15.0, 400.0))
                .height(components::tags::CHIP_H)
                .placeholder("Add a tag")
                .label("Tags")
                .on_edit(|s: &mut AppState| &mut s.add.tags)
                .on_change(|s: &mut AppState, _| {
                    sync_tags(s);
                    s.add.errors.clear();
                })
                .on_key(|s: &mut AppState, event: &KeyEvent, _tx: &mut Tx| {
                    tag_key(s, event)
                })
                .build(kit)
                .min_w(components::tags::INPUT_MIN_W)
                .fill(Color::TRANSPARENT),
        );
    components::text_field(
        col()
            .gap_by(Space::GROUP)
            .child(text("Tags").font(s::field_label()).color(colors.subtext))
            .child(
                components::tags::field(
                    colors,
                    &add.tag_chips,
                    add.tags.focused,
                    entry,
                    |s: &mut AppState, index| {
                        let _ = s.add.tag_chips.remove(index);
                    },
                )
                .key("add-tags"),
            )
            .children(
                add.errors
                    .get("tags")
                    .map(|error| validation(error, colors)),
            ),
    )
}

/// Suggestions for the tag being typed, anchored to the tag input.
pub(super) fn tag_popup(state: &AppState) -> Option<El> {
    let suggestions = tag_suggestions(state);
    if suggestions.is_empty() {
        return None;
    }
    let colors = state.colors();
    let selected = state
        .add
        .tag_suggestion
        .min(suggestions.len().saturating_sub(1));
    let mut list = col().gap_by(Space::INLINE);
    for (index, tag) in suggestions.iter().enumerate() {
        let label = tag.clone();
        list = list.child(
            row()
                .h(32.0)
                .pad_x(Space::RELATED)
                .items_center()
                .rounded(theme::Rounding::Chip)
                .fill(if index == selected {
                    theme::alpha(colors.mauve, 0.2)
                } else {
                    colors.base
                })
                .color(if index == selected {
                    colors.mauve
                } else {
                    colors.text
                })
                .role("button")
                .label(label.clone())
                .tip(format!("Adds the tag {tag} to this note."))
                .on_press_tx(move |s: &mut AppState, _| {
                    choose_tag(s, index);
                })
                .child(text(label).color(if index == selected {
                    colors.mauve
                } else {
                    colors.text
                })),
        );
    }
    let [anchor_x, y, anchor_w, h] = state.add.tag_anchor;
    let width = anchor_w.max(280.0);
    let x = anchor_x
        .min(
            state.width
                - theme::page_padding(theme::compact_content(state.width))
                    .0
                    .px()
                - width,
        )
        .max(0.0);
    Some(components::close_on_outside_press(
        components::popup(
            colors,
            "add-tag-popup",
            x,
            y + h + Space::GROUP.px(),
            width,
        )
        .pad(Space::INLINE)
        .rounded(theme::Rounding::Control)
        .child(list),
        state.add.tag_anchor,
        |s: &mut AppState| {
            s.add.tag_suggestions_dismissed = true;
        },
    ))
}
