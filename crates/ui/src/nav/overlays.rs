//! The confirmation dialog, the help sheet, and the rail's resize tooltip.

use crate::theme::Pad;
use crate::theme::Space;
use ranki_model::Rating;
use rune::{Cx, El, ScrollSpec, TextStyle, Tx, col, el, row, text};
use rune_kit::{Dialog, ScrollBar, ScrollBarStyle};

use crate::{
    app::{
        Confirmation, State as AppState, UiAction, dispatch, display_answer_key,
    },
    browse,
    components::{self, ButtonTone},
    decks, note_types, tags,
    theme::{self, Bordered, Rounding},
};

/// Dialogs and sheets owned by the shell.
pub fn overlays(state: &AppState, cx: &Cx<AppState>, layer: &mut Vec<El>) {
    divider_tooltip(state, layer);
    confirmation_dialog(state, layer);
    help_dialog(state, cx, layer);
    super::tabs::more_sheet(state, layer);
}
fn divider_tooltip(state: &AppState, layer: &mut Vec<El>) {
    let Some([x, y]) = state.nav.divider_tip else {
        return;
    };
    let action = if state.nav.compact(state) {
        "Click to expand"
    } else {
        "Click to collapse"
    };
    layer.push(
        el().key("nav-divider-tip")
            // Rounding a one-point anchor can move it off the pointer.
            .absolute(x - 1.0, y - 1.0)
            .w(2.0)
            .h(2.0)
            .motion(rune::Spring::NONE)
            .help("Drag to resize")
            .help_row(action),
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "the dialog wording reads best as one match over every confirmation"
)]
fn confirmation_dialog(state: &AppState, layer: &mut Vec<El>) {
    let Some(confirmation) = &state.confirmation else {
        return;
    };
    let (title, detail, accept, tone) = match confirmation {
        Confirmation::RemoveCards { ids, front } if ids.len() == 1 => (
            String::from("Remove card?"),
            format!("{front} will be deleted with its review history."),
            String::from("Remove card"),
            ButtonTone::Danger,
        ),
        Confirmation::RemoveCards { ids, .. } => (
            format!("Remove {} cards?", ids.len()),
            String::from("They will be deleted with their review history."),
            format!("Remove {} cards", ids.len()),
            ButtonTone::Danger,
        ),
        Confirmation::RemoveDeck { name, .. } => (
            String::from("Remove deck?"),
            format!(
                "{} and every card in it will be deleted.",
                components::deck_label(name)
            ),
            String::from("Remove deck"),
            ButtonTone::Danger,
        ),
        Confirmation::RemoveNoteType { names, .. } if names.len() == 1 => (
            String::from("Remove note type?"),
            format!(
                "{} and every note and card of it will be deleted.",
                names.first().map_or("", String::as_str)
            ),
            String::from("Remove note type"),
            ButtonTone::Danger,
        ),
        Confirmation::RemoveNoteType { names, .. } => (
            format!("Remove {} note types?", names.len()),
            String::from(
                "They will be deleted with every note and card of them.",
            ),
            format!("Remove {} note types", names.len()),
            ButtonTone::Danger,
        ),
        Confirmation::RemoveTag {
            names,
            notes,
            children,
        } if names.len() == 1 => (
            String::from("Remove tag?"),
            removed_detail(
                names.first().map_or("", String::as_str),
                *notes,
                *children,
            ),
            String::from("Remove tag"),
            ButtonTone::Danger,
        ),
        Confirmation::RemoveTag { names, .. } => (
            format!("Remove {} tags?", names.len()),
            String::from(
                "They and the tags under them will be removed from your notes.",
            ),
            format!("Remove {} tags", names.len()),
            ButtonTone::Danger,
        ),
        Confirmation::Reload => (
            String::from("Reload collection?"),
            String::from(
                "This ends the current review session and loads the latest collection.",
            ),
            String::from("Reload"),
            ButtonTone::Primary,
        ),
    };

    let colors = state.colors();
    let kit = state.kit();
    let style = theme::Style::new(colors, state.theme());
    let hints = !theme::is_mobile_width(state.width);
    let accept_button = components::dialog_button(
        style,
        tone,
        "confirm-primary",
        accept,
        hints.then_some("Enter"),
    )
    .autofocus()
    .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
        dispatch(state, UiAction::Confirm, tx);
    });
    let actions = row()
        .gap_by(Space::GROUP)
        .justify_end()
        .pad_x(Space::SECTION)
        .pad_b(Space::SECTION)
        .child(accept_button);
    // A tag or a card front can arrive as one long word, and the dialog breaks
    // its description at spaces only.
    Dialog::new("confirm", title)
        .description(breakable(&detail))
        .width((state.width - 32.0).clamp(0.0, 420.0))
        .fit()
        .open(true)
        .on_close(|app: &mut AppState| {
            app.confirmation = None;
        })
        .child(actions)
        .build(&kit, layer);
}

fn help_dialog(state: &AppState, cx: &Cx<AppState>, layer: &mut Vec<El>) {
    if !state.help_open {
        return;
    }
    let colors = state.colors();
    let kit = state.kit();
    let mobile = theme::is_mobile_width(state.width);
    let reserved = if mobile {
        theme::MOBILE_NAV_HEIGHT
    } else {
        0.0
    };
    let viewport = cx.layout("root").map_or(state.height, |rect| rect[3]);
    let height = (viewport - 32.0 - reserved).clamp(0.0, 520.0);
    let rows = col()
        .key("help-rows")
        .grow(1.0)
        .min_h(0.0)
        .gap_by(Space::GROUP)
        .scroll(ScrollSpec::default())
        .children(help_rows_el(help_rows(state), colors))
        .scroll_bar_styled(ScrollBarStyle::from_kit(&kit));
    let mut panel = col()
        .key("help-modal")
        .role("dialog")
        .label("Keyboard")
        .w((state.width - 32.0).clamp(0.0, 560.0))
        .h(height)
        .gap_by(Space::GROUP)
        .pad(Space::SECTION)
        .rounded(Rounding::Panel)
        .fill(colors.mantle)
        .rim(colors.surface0)
        .modal(true, |app: &mut AppState| app.help_open = false)
        .child(components::modal_header(
            colors,
            "Keyboard",
            |app: &mut AppState| app.help_open = false,
        ))
        .child(rows);
    if mobile {
        panel = panel.margin_b(Space::nearest(theme::MOBILE_NAV_HEIGHT));
    }

    let scrim = components::modal_scrim("help-scrim", colors);
    layer.push(components::modal_layer("help-layer", scrim, panel));
}

/// Rows with a computed key leave theirs empty: `help_rows` fills the grade
/// row and the suspend and bury rows from `[study]`.
const HELP_ROWS: [(&str, &str); 20] = [
    ("Space", "Reveal / Good"),
    ("", "Grade card"),
    ("", "Suspend card"),
    ("", "Bury card"),
    ("Ctrl Z", "Undo last action"),
    ("R", "Flip card"),
    ("S", "Study again"),
    ("Esc", "End session"),
    ("B", "Browse"),
    (",", "Settings"),
    ("N", "Next deck"),
    ("F5", "Reload collection"),
    ("A / D", "Add card / Decks"),
    ("E", "Edit card"),
    ("T", "Statistics"),
    ("G", "Tags"),
    ("Ctrl/Cmd Enter", "Save note"),
    ("Tab", "Next control"),
    ("Shift Tab", "Previous control"),
    ("?", "This sheet"),
];

/// The help sheet rows, showing the configured shortcuts and hiding the ones a
/// reviewer turned off.
fn help_rows(state: &AppState) -> Vec<(String, &'static str)> {
    let study = &state.options.study;
    let grade = [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy]
        .into_iter()
        .map(|rating| display_answer_key(study.answer_key(rating)))
        .filter(|key| !key.is_empty())
        .collect::<Vec<_>>()
        .join(" / ");
    HELP_ROWS
        .iter()
        .filter_map(|&(key, label)| {
            let shown = match label {
                "Grade card" => grade.clone(),
                "Suspend card" => display_answer_key(&study.suspend),
                "Bury card" => display_answer_key(&study.bury),
                _ => key.to_owned(),
            };
            (!shown.is_empty()).then_some((shown, label))
        })
        .collect()
}

/// Lays the rows out with a key column wide enough for the longest key.
fn help_rows_el(
    rows: Vec<(String, &'static str)>,
    colors: theme::Palette,
) -> Vec<El> {
    let longest = rows
        .iter()
        .map(|(key, _)| key.chars().count())
        .max()
        .unwrap_or(0);
    let key_width =
        (f32::from(u16::try_from(longest).unwrap_or(u16::MAX)) * 7.0 + 20.0)
            .clamp(120.0, 260.0);
    rows.into_iter()
        .map(|(key, label)| help_row(key, label, colors, key_width))
        .collect()
}

#[expect(
    clippy::too_many_arguments,
    reason = "a row is its key, its description, the palette and the column width"
)]
fn help_row(
    key: String,
    label: &'static str,
    colors: theme::Palette,
    key_width: f32,
) -> El {
    row()
        .w_full()
        .gap_by(Space::GROUP)
        .items_center()
        .child(
            col()
                .w(key_width)
                .shrink()
                .min_w(0.0)
                .items_start()
                .child(components::keycap(colors, false, key)),
        )
        .child(
            text(label)
                .font(TextStyle::new(12.0, 400.0))
                .color(colors.subtext),
        )
}

/// A zero-width space: the dialog's word wrap breaks at it and it draws nothing.
const BREAK: char = '\u{200b}';

/// A word this long can pass a dialog's width before word wrap finds a space.
const LONG_WORD: usize = 24;

/// Characters between the break opportunities a long word gets.
const BREAK_EVERY: usize = 8;

/// `detail` with a break opportunity inside every word too long to wrap.
///
/// The confirmation's description wraps at spaces, so a tag name or a card
/// front without one runs past the panel. Shorter words are left alone, and
/// the text on screen is unchanged: a zero-width space takes no room.
fn breakable(detail: &str) -> String {
    detail
        .split(' ')
        .map(breakable_word)
        .collect::<Vec<_>>()
        .join(" ")
}

/// One word, broken every [`BREAK_EVERY`] characters when it can outrun a
/// dialog's width.
fn breakable_word(word: &str) -> String {
    if word.chars().count() <= LONG_WORD {
        return word.to_owned();
    }
    let mut out = String::new();
    let mut position: usize = 0;
    for ch in word.chars() {
        if position > 0 && position.is_multiple_of(BREAK_EVERY) {
            out.push(BREAK);
        }
        out.push(ch);
        position = position.saturating_add(1);
    }
    out
}

/// What a tag removal does, spelled out for the confirmation.
///
/// Removing a tag takes the tags under it with it, so the note count only
/// speaks for the tag alone.
fn removed_detail(name: &str, notes: usize, children: usize) -> String {
    if children > 0 {
        return format!(
            "{name} and the tags under it will be removed from your notes."
        );
    }
    match notes {
        0 => format!("{name} carries no notes and will be deleted."),
        1 => format!("{name} will be removed from 1 note."),
        notes => format!("{name} will be removed from {notes} notes."),
    }
}

/// Runs the action a confirmation dialog accepted.
pub fn confirm(state: &mut AppState, tx: &mut Tx) {
    let Some(confirmation) = state.confirmation.take() else {
        return;
    };
    match confirmation {
        Confirmation::RemoveDeck { id, .. } => {
            decks::remove_deck(state, id, tx);
        }
        Confirmation::RemoveCards { ids, .. } => {
            browse::remove_cards(state, &ids, tx);
        }
        Confirmation::RemoveNoteType { ids, .. } => {
            note_types::remove_note_types(state, &ids, tx);
        }
        Confirmation::RemoveTag { names, .. } => {
            tags::remove_tags(state, &names, tx);
        }
        Confirmation::Reload => state.reload_collection(),
    }
}

#[cfg(test)]
mod tests {
    use super::{BREAK, breakable};

    #[test]
    fn a_sentence_of_short_words_is_left_alone() {
        let detail = "exam carries no notes and will be deleted.";
        assert_eq!(breakable(detail), detail);
    }

    #[test]
    fn a_long_name_breaks_inside_itself() {
        let name = "a".repeat(72);
        let detail = breakable(&format!("{name} carries no notes."));
        assert!(detail.starts_with(&format!("aaaaaaaa{BREAK}aaaaaaaa{BREAK}")));
        assert_eq!(
            detail.replace(BREAK, ""),
            format!("{name} carries no notes.")
        );
        assert_eq!(detail.matches(BREAK).count(), 8);
    }

    #[test]
    fn the_longest_word_left_alone_is_untouched() {
        let fitting = "a".repeat(super::LONG_WORD);
        assert_eq!(breakable(&fitting), fitting);
        let overlong = "a".repeat(super::LONG_WORD + 1);
        assert_eq!(breakable(&overlong).matches(BREAK).count(), 3);
    }
}
