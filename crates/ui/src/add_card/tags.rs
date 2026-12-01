//! Tags: chips, the tag entry field, and its suggestion popup.

use rune::{Color, El, Key, KeyEvent, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components, icons,
    theme::{self, Palette},
};

use super::save::validation;
use super::style as s;

const TAG_LIMIT: usize = 6;

/// Moves completed words out of the tag field and into chips.
pub(super) fn sync_tags(state: &mut AppState) {
    let words: Vec<String> = state
        .add
        .tags
        .text
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let pending = !state.add.tags.text.ends_with(char::is_whitespace);
    let (complete, remainder) = if pending {
        words
            .split_last()
            .map_or((&[][..], String::new()), |(last, rest)| {
                (rest, last.clone())
            })
    } else {
        (&words[..], String::new())
    };
    for tag in complete {
        if !state.add.tag_chips.iter().any(|known| known == tag) {
            state.add.tag_chips.push(tag.clone());
        }
    }
    state.add.tags.replace_text(remainder);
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
        Key::Backspace
            if state.add.tags.text.is_empty()
                && state.add.tags.preedit().is_none() =>
        {
            state.add.tag_chips.pop().is_some()
        }
        Key::Escape => {
            state.add.tag_suggestions_dismissed = true;
            true
        }
        _ => false,
    }
}

fn tag_chip(tag: &str, index: usize, colors: Palette) -> El {
    let remove = row()
        .size(28.0, 28.0)
        .radius(8.0)
        .items_center()
        .justify_center()
        .role("button")
        .label(format!("Remove {tag}"))
        .cursor(rune::Cursor::Pointer)
        .on_press_tx(move |s: &mut AppState, _| {
            let _ = s.add.tag_chips.remove(index);
        })
        .child(text("×").font(s::chip_remove()).color(colors.subtext));
    row()
        .min_h(s::CHIP_H)
        .px(6.0)
        .pl(12.0)
        .gap(6.0)
        .items_center()
        .radius(s::CHIP_RADIUS)
        .fill(colors.surface0)
        .child(
            text(tag.to_owned())
                .font(s::font(14.0, 400.0))
                .color(colors.text),
        )
        .child(remove)
}

/// Tag chips and the entry field.
pub(super) fn tags_group(
    state: &AppState,
    kit: &kit::Kit,
    colors: Palette,
) -> El {
    let add = &state.add;
    let mut tags = row()
        .flex_wrap()
        .gap(theme::SPACE_GROUP)
        .items_center()
        .child(components::icon(&icons::TAG_THIN, 18.0, colors.mauve));
    for (index, tag) in add.tag_chips.iter().enumerate() {
        tags = tags.child(tag_chip(tag, index, colors));
    }
    let tags_input = col()
        .key("add-tags-input")
        .on_layout_tx(|s: &mut AppState, rect, _| {
            s.add.tag_anchor = rect;
        })
        .grow(1.0)
        .min_w(s::TAG_INPUT_MIN_W)
        .child(
            kit::TextInput::new(&add.tags)
                .plain()
                .width(None)
                .text_style(s::font(15.0, 400.0))
                .height(s::CHIP_H)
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
                .min_w(120.0)
                .fill(Color::TRANSPARENT),
        );
    let tags_row = tags.child(tags_input);
    let outline = if add.errors.contains_key("tags") {
        colors.red
    } else if add.tags.focused {
        colors.mauve
    } else {
        colors.surface0
    };
    col()
        .gap(8.0)
        .child(text("Tags").font(s::field_label()).color(colors.subtext))
        .child(
            col()
                .key("add-tags")
                .min_h(s::TAG_MIN_H)
                .px(s::TAG_PAD_X)
                .py(s::TAG_PAD_Y)
                .justify_center()
                .radius(16.0)
                .border(1.0, outline)
                .fill(colors.base)
                .child(tags_row),
        )
        .children(
            add.errors
                .get("tags")
                .map(|error| validation(error, colors)),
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
    let mut list = col().gap(theme::SPACE_INLINE);
    for (index, tag) in suggestions.iter().enumerate() {
        let label = tag.clone();
        list = list.child(
            row()
                .h(32.0)
                .px(theme::SPACE_RELATED)
                .items_center()
                .radius(8.0)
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
    let [anchor_x, y, _w, h] = state.add.tag_anchor;
    let width = 280.0;
    let x = anchor_x
        .min(
            state.width
                - theme::page_padding(theme::compact_content(state.width)).0
                - width,
        )
        .max(0.0);
    Some(
        components::popup(
            colors,
            "add-tag-popup",
            x,
            y + h + theme::SPACE_GROUP,
            width,
        )
        .padding(theme::SPACE_INLINE)
        .radius(12.0)
        .on_background_press_tx(|s: &mut AppState, _tx: &mut Tx| {
            s.add.tag_suggestions_dismissed = true;
        })
        .child(list),
    )
}
