//! The confirmation dialog, the help sheet, and the rail's resize tooltip.

use crate::theme::Pad;
use crate::theme::Space;
use ranki_motion::{AttentionState, RejectedState};
use rune::{Align, Cx, El, TextStyle, Tx, col, edit_access, el, row, text};
use rune_kit::Dialog;

use crate::{
    app::{
        Confirmation, State as AppState, UiAction, dispatch, keymap,
        keymap::{Action, Group, Refusal},
    },
    browse,
    components::{self, Tone},
    decks, icons, note_types, tags,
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
            Tone::Destructive,
        ),
        Confirmation::RemoveCards { ids, .. } => (
            format!("Remove {} cards?", ids.len()),
            String::from("They will be deleted with their review history."),
            format!("Remove {} cards", ids.len()),
            Tone::Destructive,
        ),
        Confirmation::RemoveDeck { name, .. } => (
            String::from("Remove deck?"),
            format!(
                "{} and every card in it will be deleted.",
                components::deck_label(name)
            ),
            String::from("Remove deck"),
            Tone::Destructive,
        ),
        Confirmation::RemoveNoteType { names, .. } if names.len() == 1 => (
            String::from("Remove note type?"),
            format!(
                "{} and every note and card of it will be deleted.",
                names.first().map_or("", String::as_str)
            ),
            String::from("Remove note type"),
            Tone::Destructive,
        ),
        Confirmation::RemoveNoteType { names, .. } => (
            format!("Remove {} note types?", names.len()),
            String::from(
                "They will be deleted with every note and card of them.",
            ),
            format!("Remove {} note types", names.len()),
            Tone::Destructive,
        ),
        Confirmation::RemoveUnusedNoteTypes { ids } if ids.len() == 1 => (
            String::from("Delete unused note type?"),
            String::from("No card uses it, so it is deleted."),
            String::from("Delete note type"),
            Tone::Destructive,
        ),
        Confirmation::RemoveUnusedNoteTypes { ids } => (
            format!("Delete {} unused note types?", ids.len()),
            String::from("No card uses them, so they are deleted."),
            format!("Delete {} note types", ids.len()),
            Tone::Destructive,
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
            Tone::Destructive,
        ),
        Confirmation::RemoveTag { names, .. } => (
            format!("Remove {} tags?", names.len()),
            String::from(
                "They and the tags under them will be removed from your notes.",
            ),
            format!("Remove {} tags", names.len()),
            Tone::Destructive,
        ),
        Confirmation::RemoveUnusedTags { tags } => (
            String::from("Delete unused tags?"),
            unused_tags_detail(*tags),
            String::from("Delete unused tags"),
            Tone::Destructive,
        ),
        Confirmation::Reload => (
            String::from("Reload collection?"),
            String::from(
                "This ends the current review session and loads the latest collection.",
            ),
            String::from("Reload"),
            Tone::Primary,
        ),
        Confirmation::RestoreShortcuts => (
            String::from("Restore default shortcuts?"),
            String::from(
                "Every shortcut goes back to its default key. Your other settings stay as they are.",
            ),
            String::from("Restore defaults"),
            Tone::Primary,
        ),
    };

    let colors = state.colors();
    let kit = state.kit();
    let style = theme::Style::new(colors, state.theme());
    let hints = !theme::is_mobile_width(state.width);
    let glyph = if tone == Tone::Destructive {
        &icons::TRASH
    } else {
        &icons::CHECK
    };
    let accept_button = components::dialog_button(
        style,
        tone,
        glyph,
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

/// Closes the sheet and drops a row that was still listening.
pub fn close_help(state: &mut AppState) {
    state.help_open = false;
    state.nav.help_capture = None;
    state.nav.help_draft = rune::TextEdit::new(String::new());
}

#[expect(
    clippy::too_many_lines,
    reason = "the sheet's frame, list, and footer read as one dialog"
)]
fn help_dialog(state: &AppState, cx: &Cx<AppState>, layer: &mut Vec<El>) {
    if !state.help_open {
        return;
    }
    let colors = state.colors();
    let style = theme::Style::new(colors, state.theme());
    let kit = state.kit();
    let mobile = theme::is_mobile_width(state.width);
    let reserved = if mobile {
        theme::MOBILE_NAV_HEIGHT
    } else {
        0.0
    };
    let viewport = cx.layout("root").map_or(state.height, |rect| rect[3]);
    let height = (viewport - 32.0 - reserved).clamp(0.0, 640.0);
    let rows = col()
        .key("help-rows")
        .w_full()
        .gap_by(Space::RELATED)
        .children(shortcut_sections(state, colors));
    let changed = Action::ALL
        .into_iter()
        .any(|action| state.options.shortcuts.get(action.id()).is_some());
    let mut actions = row()
        .w_full()
        .items_center()
        .justify_end()
        .gap_by(Space::GROUP);
    if changed {
        actions = actions.child(
            components::button(
                style,
                Tone::Neutral,
                &icons::UNDO,
                "Restore defaults",
            )
            .key("help-restore")
            .on_press_tx(|state: &mut AppState, _tx| {
                close_help(state);
                state.confirmation = Some(Confirmation::RestoreShortcuts);
            }),
        );
    }
    actions = actions.child(
        components::button(style, Tone::Primary, &icons::CHECK, "Done")
            .key("help-done")
            .on_press_tx(|state: &mut AppState, _tx| close_help(state)),
    );
    let body = col()
        .w_full()
        .gap_by(Space::GROUP)
        .child(
            text(if mobile {
                "Tap a key to type a new one. Cancel keeps the old key."
            } else {
                "Click a key to change it. Backspace clears it, Esc cancels."
            })
            .w_full()
            .font(TextStyle::new(12.0, 400.0))
            .color(colors.subtext),
        )
        .child(rows);
    let footer = col()
        .w_full()
        .gap_by(Space::GROUP)
        .child(components::divider(colors.surface0))
        .child(actions);
    let mut dialog = components::Modal::new(
        "help",
        "Shortcuts",
        (state.width - 32.0).clamp(0.0, 560.0),
        height,
        body,
        close_help,
    )
    .keys(|app: &mut AppState, event: &rune::KeyEvent, tx: &mut Tx| {
        if app.nav.help_capture.is_none() {
            return false;
        }
        let consumed = keymap::capture(app, event);
        if consumed {
            tx.instant();
        }
        consumed
    })
    .footer(footer);
    if mobile {
        dialog = dialog.inset(Space::nearest(theme::MOBILE_NAV_HEIGHT));
    }
    layer.push(dialog.build(style, &kit));
}

/// The groups of rebindable shortcuts, then the keys the system owns.
fn shortcut_sections(state: &AppState, colors: theme::Palette) -> Vec<El> {
    let mut sections = Vec::new();
    for group in Group::ALL {
        let mut list = col().w_full().gap_by(Space::INLINE);
        for action in Action::ALL
            .into_iter()
            .filter(|action| action.group() == group)
        {
            list = list.child(shortcut_row(state, colors, action));
        }
        sections.push(
            col()
                .key(format!("help-group-{}", group.id()))
                .w_full()
                .gap_by(Space::INLINE)
                .child(group_heading(colors, group.label()))
                .child(list),
        );
    }
    sections.push(system_section(colors));
    sections
}

fn group_heading(colors: theme::Palette, label: &str) -> El {
    text(label.to_uppercase())
        .w_full()
        .pad_x(Space::GROUP)
        .font(TextStyle::new(11.0, 600.0))
        .color(colors.overlay)
}

/// One shortcut: its name, its key, and the state of a rebind.
fn shortcut_row(
    state: &AppState,
    colors: theme::Palette,
    action: Action,
) -> El {
    let sequence = keymap::key(&state.options.shortcuts, action);
    let changed = state.options.shortcuts.get(action.id()).is_some();
    let capture = state
        .nav
        .help_capture
        .as_ref()
        .filter(|live| live.action == action);
    let mut line = row()
        .w_full()
        .h(34.0)
        .items_center()
        .gap_by(Space::GROUP)
        .child(
            text(action.label())
                .font(TextStyle::new(13.0, 400.0))
                .color(colors.text)
                .truncate()
                .help_when_truncated(action.label()),
        )
        .child(el().grow(1.0));
    if let Some(listening) = capture {
        if listening.typed {
            line = line
                .child(typed_field(
                    state,
                    colors,
                    action,
                    listening.refusal.is_some(),
                ))
                .child(cancel_capture(colors));
        } else if let Some(refusal) = &listening.refusal {
            line = line
                .child(refused_keycap(colors, refusal.sequence()))
                .child(cancel_capture(colors));
        } else {
            line = line
                .child(listening_keycap(colors, action))
                .child(cancel_capture(colors));
        }
    } else {
        if changed {
            line = line.child(reset_button(state, colors, action));
        }
        line = line.child(keycap_button(colors, action, sequence));
    }

    // Why a key did not bind takes a line of its own, so a long action name
    // and a long holder name never squeeze the row's text out of the sheet.
    let mut row = col()
        .key(format!("help-row-{}", action.id()))
        .w_full()
        .pad_x(Space::GROUP)
        .child(line);
    if let Some(reason) = capture
        .and_then(|listening| listening.refusal.as_ref())
        .map(Refusal::reason)
    {
        row = row.child(refusal_text(colors, reason)).pad_b(Space::GROUP);
    }

    // The preset holds its away offset until the next commit returns it, so
    // the row nudges only while the refusal is fresh.
    let refused = capture.is_some_and(|listening| listening.refusal.is_some())
        && state.nav.help_refused_at.is_some();
    let playing = state.animations();
    let motion = ranki_motion::animations();
    let nudged = motion.rejected.apply(
        row,
        if refused {
            RejectedState::Rejected
        } else {
            RejectedState::Clear
        },
        playing,
    );
    motion.attention.apply(
        nudged,
        if capture.is_some() {
            AttentionState::Attentive
        } else {
            AttentionState::Rest
        },
        playing,
    )
}

/// The key that rebinds an action when pressed.
fn keycap_button(colors: theme::Palette, action: Action, sequence: &str) -> El {
    let empty = sequence.is_empty();
    let ink = if empty {
        colors.overlay
    } else {
        theme::keycap_ink(colors)
    };
    let shades = components::Shades {
        border: colors.surface1,
        fill: if empty {
            theme::alpha(colors.surface1, 0.0)
        } else {
            colors.surface1
        },
        ink,
        hover: theme::blend(colors.surface1, colors.overlay, 0.18),
        press: theme::blend(colors.surface1, colors.crust, 0.12),
        focus: colors.mauve,
    };
    let font = if empty {
        TextStyle::new(11.0, 400.0)
    } else {
        TextStyle::new(11.0, 600.0).mono()
    };
    let label = format!(
        "{}: {}. Press to change.",
        action.label(),
        keycap_text(sequence)
    );
    components::pressable(
        shades,
        row()
            .key(format!("help-key-{}", action.id()))
            .role("button")
            .label(label)
            .h(24.0)
            .min_w(28.0)
            .pad_x(Space::GROUP)
            .rounded(Rounding::Chip)
            .fill(shades.fill)
            .items_center()
            .justify_center()
            .focusable(true)
            .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                keymap::listen(
                    state,
                    action,
                    theme::is_mobile_width(state.width),
                );
                tx.instant();
            })
            .child(text(keycap_text(sequence)).font(font).color(ink)),
    )
}

/// The keycap a listening row shows until a key arrives.
fn listening_keycap(colors: theme::Palette, action: Action) -> El {
    let shades = capture_shades(colors.mauve);
    components::pressable(
        shades,
        row()
            .key(format!("help-listening-{}", action.id()))
            .role("button")
            .label(format!("{}: press a key to change it.", action.label()))
            .h(24.0)
            .pad_x(Space::GROUP)
            .rounded(Rounding::Chip)
            .fill(theme::alpha(colors.mauve, 0.14))
            .items_center()
            .justify_center()
            .focusable(true)
            .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                keymap::listen(
                    state,
                    action,
                    theme::is_mobile_width(state.width),
                );
                tx.instant();
            })
            .child(
                text("Press keys…")
                    .font(TextStyle::new(12.0, 500.0))
                    .color(colors.mauve),
            ),
    )
}

/// The refused keycap, showing the key another action already holds.
fn refused_keycap(colors: theme::Palette, sequence: &str) -> El {
    row()
        .h(24.0)
        .min_w(28.0)
        .pad_x(Space::GROUP)
        .rounded(Rounding::Chip)
        .fill(theme::alpha(colors.red, 0.12))
        .rim(colors.red)
        .items_center()
        .justify_center()
        .child(
            text(keycap_text(sequence))
                .font(TextStyle::new(11.0, 600.0).mono())
                .color(colors.red),
        )
}

fn refusal_text(colors: theme::Palette, reason: String) -> El {
    text(reason.as_str())
        .truncate()
        .font(TextStyle::new(11.0, 400.0))
        .color(colors.red)
        .help_when_truncated(reason)
}

/// The field a touch device types its sequence into. Keys land in the field,
/// not in the sheet's key handler, so the soft keyboard can open.
#[expect(
    clippy::too_many_arguments,
    reason = "the field needs its state, palette, action, and refused flag"
)]
fn typed_field(
    state: &AppState,
    colors: theme::Palette,
    action: Action,
    refused: bool,
) -> El {
    let current = keymap::key(&state.options.shortcuts, action);
    let field = rune::text_input(
        &state.nav.help_draft,
        TextStyle::new(13.0, 500.0).mono(),
    )
    .single_line()
    .focusable(true)
    .autofocus()
    .key("help-capture")
    .label(format!("New key for {}", action.label()))
    .placeholder(keycap_text(current), colors.overlay)
    .align(Align::Center)
    .grow(1.0)
    .shrink()
    .min_w(90.0)
    .h(30.0)
    .on_edit(edit_access(|state: &mut AppState| {
        &mut state.nav.help_draft
    }))
    .on_input_change(|app: &mut AppState, _tx| {
        if let Some(listening) = app.nav.help_capture.as_mut() {
            listening.refusal = None;
        }
    })
    .on_submit(move |app: &mut AppState, _tx| {
        keymap::submit_typed(app, action);
    });
    if refused {
        return field.rim(colors.red);
    }
    field
}

/// The way back out of a listening row, for touch and pointer.
fn cancel_capture(colors: theme::Palette) -> El {
    let shades = components::Shades {
        border: theme::alpha(colors.surface0, 0.0),
        fill: theme::alpha(colors.surface0, 0.0),
        ink: colors.subtext,
        hover: colors.surface0,
        press: colors.surface1,
        focus: colors.mauve,
    };
    components::pressable(
        shades,
        row()
            .key("help-cancel")
            .role("button")
            .label("Cancel")
            .h(24.0)
            .pad_x(Space::GROUP)
            .rounded(Rounding::Chip)
            .items_center()
            .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                state.nav.help_capture = None;
                tx.instant();
            })
            .child(
                text("Cancel")
                    .font(TextStyle::new(12.0, 400.0))
                    .color(colors.subtext),
            ),
    )
}

/// The reset arrow a changed row shows, so a key can go back to its default.
fn reset_button(
    state: &AppState,
    colors: theme::Palette,
    action: Action,
) -> El {
    let style = theme::Style::new(colors, state.theme());
    components::icon_button_sized(
        style,
        Tone::Ghost,
        &icons::UNDO,
        22.0,
        13.0,
        format!(
            "Reset {} to {}",
            action.label(),
            keycap_text(action.default_key())
        ),
    )
    .key(format!("help-reset-{}", action.id()))
    .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
        keymap::reset(state, action);
        tx.instant();
    })
}

fn capture_shades(accent: rune::Color) -> components::Shades {
    components::Shades {
        border: accent,
        fill: theme::alpha(accent, 0.14),
        ink: accent,
        hover: theme::alpha(accent, 0.2),
        press: theme::alpha(accent, 0.26),
        focus: accent,
    }
}

fn keycap_text(sequence: &str) -> String {
    let shown = keymap::display(sequence);
    if shown.is_empty() {
        String::from("None")
    } else {
        shown
    }
}

/// The keys that move focus, which cannot be rebound.
fn system_section(colors: theme::Palette) -> El {
    let mut list = col()
        .w_full()
        .gap_by(Space::INLINE)
        .child(group_heading(colors, "System"))
        .child(
            text("Tab moves focus, so it always works and cannot be changed.")
                .w_full()
                .pad_x(Space::GROUP)
                .font(TextStyle::new(11.0, 400.0))
                .color(colors.overlay),
        );
    for (label, key) in
        [("Next control", "Tab"), ("Previous control", "Shift+Tab")]
    {
        list = list.child(system_row(colors, label, key));
    }
    list
}

fn system_row(colors: theme::Palette, label: &str, key: &str) -> El {
    row()
        .w_full()
        .h(34.0)
        .items_center()
        .gap_by(Space::GROUP)
        .pad_x(Space::GROUP)
        .child(
            text(label)
                .font(TextStyle::new(13.0, 400.0))
                .color(colors.text),
        )
        .child(el().grow(1.0))
        .child(
            row()
                .h(24.0)
                .min_w(28.0)
                .pad_x(Space::GROUP)
                .rounded(Rounding::Chip)
                .fill(colors.surface0)
                .items_center()
                .justify_center()
                .child(
                    text(key)
                        .font(TextStyle::new(11.0, 600.0).mono())
                        .color(colors.overlay),
                ),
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

/// What a delete of unused tags does, spelled out for the confirmation.
fn unused_tags_detail(tags: usize) -> String {
    match tags {
        1 => String::from("1 tag that no note uses will be deleted."),
        tags => format!("{tags} tags that no note uses will be deleted."),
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
        Confirmation::RemoveUnusedNoteTypes { ids } => {
            note_types::remove_unused(state, &ids, tx);
        }
        Confirmation::RemoveTag { names, .. } => {
            tags::remove_tags(state, &names, tx);
        }
        Confirmation::RemoveUnusedTags { .. } => tags::remove_unused(state),
        Confirmation::Reload => state.reload_collection(),
        Confirmation::RestoreShortcuts => keymap::restore_defaults(state),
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
