//! Tag chips and the field that adds them.

use rune::{Cursor, El, Family, TextEdit, TextStyle, col, row, text};

use super::icon;
use crate::{
    icons,
    theme::{self, Palette},
};

/// A chip's height, and the height of the entry field beside it.
pub const CHIP_H: f32 = 36.0;
pub const CHIP_RADIUS: f32 = 10.0;
const CHIP_PAD_LEFT: f32 = 12.0;
const CHIP_PAD_RIGHT: f32 = 6.0;
const CHIP_GAP: f32 = 6.0;
/// The box's smallest height: one chip row and its padding.
pub const MIN_H: f32 = 60.0;
pub const PAD_X: f32 = 12.0;
pub const PAD_Y: f32 = 8.0;
/// The narrowest the entry field gets before the chips wrap around it.
pub const INPUT_MIN_W: f32 = 120.0;

/// Chip label.
const fn chip_font() -> TextStyle {
    TextStyle::new(14.0, 400.0).family(Family::Named("Inter, Liberation Sans"))
}

/// Chip remove button label.
const fn remove_font() -> TextStyle {
    TextStyle::new(16.0, 400.0).family(Family::Named("Arial"))
}

/// Moves completed words out of the field and into chips, so a space adds the
/// word before it as a tag.
pub fn sync(input: &mut TextEdit, chips: &mut Vec<String>) {
    let words: Vec<String> =
        input.text.split_whitespace().map(str::to_owned).collect();
    let pending = !input.text.ends_with(char::is_whitespace);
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
        if !chips.iter().any(|known| known == tag) {
            chips.push(tag.clone());
        }
    }
    input.replace_text(remainder);
}

/// Drops the last chip when the field holds nothing, as a backspace past the
/// first character does.
pub fn pop(input: &TextEdit, chips: &mut Vec<String>) -> bool {
    input.text.is_empty() && input.preedit().is_none() && chips.pop().is_some()
}

/// The chips, followed by whatever is still half typed in the field.
pub fn collected(chips: &[String], input: &TextEdit) -> Vec<String> {
    let mut tags = chips.to_vec();
    for tag in input.text.split_whitespace() {
        if !tags.iter().any(|known| known == tag) {
            tags.push(tag.to_owned());
        }
    }
    tags
}

fn chip<S: 'static>(
    tag: &str,
    colors: Palette,
    on_remove: impl Fn(&mut S) + Clone + 'static,
) -> El {
    row()
        .min_h(CHIP_H)
        .pl(CHIP_PAD_LEFT)
        .pr(CHIP_PAD_RIGHT)
        .gap(CHIP_GAP)
        .items_center()
        .radius(CHIP_RADIUS)
        .fill(colors.surface0)
        .child(text(tag.to_owned()).font(chip_font()).color(colors.text))
        .child(
            row()
                .size(28.0, 28.0)
                .radius(8.0)
                .items_center()
                .justify_center()
                .role("button")
                .label(format!("Remove {tag}"))
                .cursor(Cursor::Pointer)
                .on_press_tx(move |s: &mut S, _| on_remove(s))
                .child(text("×").font(remove_font()).color(colors.subtext)),
        )
}

/// The box holding the chips and the entry field the caller built.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "the box takes its colors, chips, focus, entry, and removal handler"
)]
pub fn field<S: 'static>(
    colors: Palette,
    chips: &[String],
    focused: bool,
    entry: El,
    on_remove: impl Fn(&mut S, usize) + Clone + 'static,
) -> El {
    let mut tags = row()
        .flex_wrap()
        .gap(theme::SPACE_GROUP)
        .items_center()
        .child(icon(&icons::TAG_THIN, 18.0, colors.mauve));
    for (index, tag) in chips.iter().enumerate() {
        let remove = on_remove.clone();
        tags = tags.child(chip(tag, colors, move |s: &mut S| remove(s, index)));
    }
    col()
        .min_h(MIN_H)
        .px(PAD_X)
        .py(PAD_Y)
        .justify_center()
        .radius(16.0)
        .border(
            1.0,
            if focused {
                colors.mauve
            } else {
                colors.surface0
            },
        )
        .fill(colors.base)
        .child(tags.child(entry))
}
