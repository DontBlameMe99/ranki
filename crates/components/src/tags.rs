//! Tag chips and the field that adds them.

use rune::{Cursor, El, Family, TextEdit, TextStyle, col, row, text};

use super::icon;
use crate::theme::Pad;
use crate::theme::Space;
use crate::{
    icons,
    theme::{self, Bordered, Palette, Rounding},
};

/// A chip's height, and the height of the entry field beside it.
pub const CHIP_H: f32 = 36.0;
const CHIP_PAD_LEFT: Space = Space::RELATED;
const CHIP_PAD_RIGHT: Space = Space::GROUP;
const CHIP_GAP: Space = Space::GROUP;
/// The box's smallest height: one chip row and its padding.
pub const MIN_H: f32 = 60.0;
pub const PAD_X: Space = Space::RELATED;
pub const PAD_Y: Space = Space::GROUP;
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
#[must_use]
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
    let hue = theme::tag_hue(tag, colors);
    row()
        .min_h(CHIP_H)
        .pad_l(CHIP_PAD_LEFT)
        .pad_r(CHIP_PAD_RIGHT)
        .gap_by(CHIP_GAP)
        .items_center()
        .rounded(Rounding::Chip)
        .fill(theme::alpha(hue, 0.16))
        .child(
            text(tag.to_owned())
                .font(chip_font())
                .color(theme::tag_ink(hue, colors)),
        )
        .child(
            row()
                .size(28.0, 28.0)
                .rounded(Rounding::Chip)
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
        .gap_by(Space::GROUP)
        .items_center()
        .child(icon(&icons::TAG_THIN, 18.0, colors.mauve));
    for (index, tag) in chips.iter().enumerate() {
        let remove = on_remove.clone();
        tags = tags.child(chip(tag, colors, move |s: &mut S| remove(s, index)));
    }
    col()
        .min_h(MIN_H)
        .pad_x(PAD_X)
        .pad_y(PAD_Y)
        .justify_center()
        .rounded(Rounding::Panel)
        .rim(if focused {
            colors.mauve
        } else {
            colors.surface0
        })
        .fill(colors.base)
        .child(tags.child(entry))
}

#[cfg(test)]
mod tests {
    use proptest::collection::vec;
    use proptest::prelude::*;
    use proptest::sample::select;
    use rune::TextEdit;

    use super::{collected, pop, sync};

    const POOL: [&str; 5] = ["a", "Tag", "tag", "x::y", "b"];

    // 0e8282d8 moved this algorithm into components for the browse prompt
    // to share with the add-card field. Sync only files completed words
    // into chips, so the collected tags never change across it.
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn sync_keeps_every_tag_and_leaves_the_pending_word(
            tokens in vec(select(POOL.to_vec()), 0..6),
            sep in select(vec![" ", "  ", "\t"]),
            trailing in select(vec!["", " ", "\t"]),
            leading in select(vec!["", " "]),
            chip_picks in vec(0usize..5, 0..3),
        ) {
            let mut chips: Vec<String> = Vec::new();
            for pick in &chip_picks {
                let tag = POOL[*pick].to_owned();
                if !chips.contains(&tag) {
                    chips.push(tag);
                }
            }
            let text = format!("{leading}{}{trailing}", tokens.join(sep));
            let ends_with_space = text.ends_with(char::is_whitespace);
            let mut input = TextEdit::new(text);
            let before = collected(&chips, &input);

            sync(&mut input, &mut chips);

            prop_assert_eq!(&collected(&chips, &input), &before);
            if ends_with_space || tokens.is_empty() {
                prop_assert_eq!(input.text.as_str(), "");
            } else {
                prop_assert_eq!(
                    input.text.as_str(),
                    tokens.last().copied().unwrap_or_default()
                );
            }
            for (index, tag) in chips.iter().enumerate() {
                prop_assert!(!chips[..index].contains(tag), "{}", tag);
            }

            let chips_after = chips.clone();
            let text_after = input.text.clone();
            sync(&mut input, &mut chips);
            prop_assert_eq!(&chips, &chips_after);
            prop_assert_eq!(input.text.as_str(), text_after.as_str());
        }

        // The preedit arm of `pop` stays uncovered here: TextEdit exposes no
        // test setter for an IME composition.
        #[test]
        fn pop_takes_a_chip_only_from_an_empty_field(
            text in select(vec!["", "a", " "]),
            pool_tags in vec(select(POOL.to_vec()), 0..3),
        ) {
            let input = TextEdit::new(text);
            let mut chips: Vec<String> = pool_tags.iter().map(|tag| (*tag).to_owned()).collect();
            let want = text.is_empty() && !chips.is_empty();
            let before_len = chips.len();
            prop_assert_eq!(pop(&input, &mut chips), want);
            prop_assert_eq!(
                chips.len(),
                if want {
                    before_len.saturating_sub(1)
                } else {
                    before_len
                }
            );
        }
    }
}
