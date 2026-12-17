use crate::theme::Pad;
use crate::theme::Space;
use rune::{
    Align, Cursor, Cx, El, TextStyle, Tx, col, edit_access, el, row, text,
};
use rune_kit::Dialog;

use crate::{
    app::{
        Confirmation, State as AppState, UiAction, dispatch, keymap,
        keymap::{Action, Group, Refusal},
    },
    browse,
    components::{self, BuildButton as _, Tone},
    deck_options, decks, icons, note_types, tags,
    theme::{self, Bordered, Rounding},
};

pub fn overlays(state: &AppState, cx: &Cx<AppState>, layer: &mut Vec<El>) {
    confirmation_dialog(state, layer);
    help_dialog(state, cx, layer);
    super::tabs::more_sheet(state, layer);
}

struct ConfirmCopy {
    title: String,
    detail: String,
    accept: String,
    tone: Tone,
}

fn removal_copy(confirmation: &Confirmation) -> Option<ConfirmCopy> {
    match confirmation {
        Confirmation::RemoveCards { ids, front } if ids.len() == 1 => {
            Some(ConfirmCopy {
                title: String::from("Remove card?"),
                detail: format!(
                    "{front} will be deleted with its review history."
                ),
                accept: String::from("Remove card"),
                tone: Tone::Destructive,
            })
        }
        Confirmation::RemoveCards { ids, .. } => Some(ConfirmCopy {
            title: format!("Remove {} cards?", ids.len()),
            detail: String::from(
                "They will be deleted with their review history.",
            ),
            accept: format!("Remove {} cards", ids.len()),
            tone: Tone::Destructive,
        }),
        Confirmation::RemoveDeck { name, .. } => Some(ConfirmCopy {
            title: String::from("Remove deck?"),
            detail: format!(
                "{} and every card in it will be deleted.",
                components::deck_label(name)
            ),
            accept: String::from("Remove deck"),
            tone: Tone::Destructive,
        }),
        Confirmation::RemoveNoteType { names, .. } if names.len() == 1 => {
            Some(ConfirmCopy {
                title: String::from("Remove note type?"),
                detail: format!(
                    "{} and every note and card of it will be deleted.",
                    names.first().map_or("", String::as_str)
                ),
                accept: String::from("Remove note type"),
                tone: Tone::Destructive,
            })
        }
        Confirmation::RemoveNoteType { names, .. } => Some(ConfirmCopy {
            title: format!("Remove {} note types?", names.len()),
            detail: String::from(
                "They will be deleted with every note and card of them.",
            ),
            accept: format!("Remove {} note types", names.len()),
            tone: Tone::Destructive,
        }),
        Confirmation::RemoveUnusedNoteTypes { ids } if ids.len() == 1 => {
            Some(ConfirmCopy {
                title: String::from("Delete unused note type?"),
                detail: String::from("No card uses it, so it is deleted."),
                accept: String::from("Delete note type"),
                tone: Tone::Destructive,
            })
        }
        Confirmation::RemoveUnusedNoteTypes { ids } => Some(ConfirmCopy {
            title: format!("Delete {} unused note types?", ids.len()),
            detail: String::from("No card uses them, so they are deleted."),
            accept: format!("Delete {} note types", ids.len()),
            tone: Tone::Destructive,
        }),
        Confirmation::RemoveTag { .. }
        | Confirmation::RemoveUnusedTags { .. }
        | Confirmation::RescheduleDeck { .. } => None,
    }
}

fn other_copy(confirmation: &Confirmation) -> ConfirmCopy {
    match confirmation {
        Confirmation::RemoveTag {
            names,
            notes,
            children,
        } if names.len() == 1 => ConfirmCopy {
            title: String::from("Remove tag?"),
            detail: removed_detail(
                names.first().map_or("", String::as_str),
                *notes,
                *children,
            ),
            accept: String::from("Remove tag"),
            tone: Tone::Destructive,
        },
        Confirmation::RemoveTag { names, .. } => ConfirmCopy {
            title: format!("Remove {} tags?", names.len()),
            detail: String::from(
                "They and the tags under them will be removed from your notes.",
            ),
            accept: format!("Remove {} tags", names.len()),
            tone: Tone::Destructive,
        },
        Confirmation::RemoveUnusedTags { tags } => ConfirmCopy {
            title: String::from("Delete unused tags?"),
            detail: unused_tags_detail(*tags),
            accept: String::from("Delete unused tags"),
            tone: Tone::Destructive,
        },
        Confirmation::RescheduleDeck { .. } => ConfirmCopy {
            title: String::from("Reschedule cards?"),
            detail: String::from(
                "Due dates in this deck are recomputed from each card last review at the new retention.",
            ),
            accept: String::from("Reschedule"),
            tone: Tone::Primary,
        },
        Confirmation::RemoveCards { .. }
        | Confirmation::RemoveDeck { .. }
        | Confirmation::RemoveNoteType { .. }
        | Confirmation::RemoveUnusedNoteTypes { .. } => ConfirmCopy {
            title: String::from("Confirm"),
            detail: String::new(),
            accept: String::from("Confirm"),
            tone: Tone::Primary,
        },
    }
}

fn confirmation_copy(confirmation: &Confirmation) -> ConfirmCopy {
    removal_copy(confirmation).unwrap_or_else(|| other_copy(confirmation))
}

fn confirmation_dialog(state: &AppState, layer: &mut Vec<El>) {
    let Some(confirmation) = &state.confirmation else {
        return;
    };
    let ConfirmCopy {
        title,
        detail,
        accept,
        tone,
    } = confirmation_copy(confirmation);
    let colors = state.colors();
    let kit = state.kit();
    let style = theme::Style::new(colors, state.theme());
    let hints = !theme::is_mobile_width(state.width);
    let glyph = if tone == Tone::Destructive {
        &icons::TRASH
    } else {
        &icons::CHECK
    };
    let accept_button = components::Button::new(style, tone, glyph)
        .key("confirm-primary")
        .keycap(hints.then_some("Enter"))
        .app(accept)
        .autofocus()
        .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
            dispatch(state, &UiAction::Confirm, tx);
        });
    let actions = row()
        .gap_by(Space::GROUP)
        .justify_end()
        .pad_x(Space::SECTION)
        .pad_b(Space::SECTION)
        .child(accept_button);
    Dialog::new("confirm", title)
        .preserve_focus_on_body_press(false)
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

pub fn close_help(state: &mut AppState) {
    state.set_help_open(false);
    state.nav.help.capture = None;
    state.nav.help.draft = rune::TextEdit::new(String::new());
}

fn help_dialog(state: &AppState, cx: &Cx<AppState>, layer: &mut Vec<El>) {
    if !state.help_open() {
        return;
    }
    let colors = state.colors();
    let style = theme::Style::new(colors, state.theme());
    let kit = state.kit();
    let (width, height, mobile) = components::dialog_size(
        state,
        cx,
        components::DialogBounds {
            max_width: 560.0,
            max_height: 640.0,
        },
    );
    let rows = col()
        .key("help-rows")
        .w_full()
        .gap_by(Space::RELATED)
        .children(shortcut_sections(state, colors));
    let actions = row()
        .w_full()
        .items_center()
        .justify_end()
        .gap_by(Space::GROUP)
        .child(
            components::Button::new(style, Tone::Primary, &icons::CHECK)
                .app("Done")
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
    let dialog = components::Modal::new("help", "Shortcuts", close_help)
        .size(width, height)
        .body(body)
        .keys(|app: &mut AppState, event: &rune::KeyEvent, tx: &mut Tx| {
            if app.nav.help.capture.is_none() {
                return false;
            }
            let consumed = keymap::capture(app, event);
            if consumed {
                tx.instant();
            }
            consumed
        })
        .footer(footer)
        .inset_if_mobile(mobile);
    layer.extend(dialog.build(style, &kit));
}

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

fn shortcut_row(
    state: &AppState,
    colors: theme::Palette,
    action: Action,
) -> El {
    let sequence = keymap::key(&state.options.shortcuts, action);
    let changed = state.options.shortcuts.get(action.id()).is_some();
    let capture = state
        .nav
        .help
        .capture
        .as_ref()
        .filter(|live| live.action == action);
    let mut line = row()
        .w_full()
        .h(44.0)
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
                .child(typed_field(TypedField {
                    state,
                    colors,
                    action,
                    refused: listening.refusal.is_some(),
                }))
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
    row
}

fn keycap_shell(min_w: Option<f32>, fill: rune::Color) -> El {
    let mut shell = row()
        .h(24.0)
        .pad_x(Space::GROUP)
        .rounded(Rounding::Chip)
        .fill(fill)
        .items_center()
        .justify_center();
    if let Some(floor) = min_w {
        shell = shell.min_w(floor);
    }
    shell
}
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
    row()
        .key(format!("help-key-{}", action.id()))
        .role("button")
        .label(label)
        .focusable(true)
        .min_w(44.0)
        .h(44.0)
        .items_center()
        .justify_center()
        .rounded(Rounding::Chip)
        .hover_fill(shades.hover)
        .focus_ring(2.0, 2.0, shades.focus)
        .cursor(Cursor::Pointer)
        .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
            keymap::listen(state, action, theme::is_mobile_width(state.width));
            tx.instant();
        })
        .child(
            keycap_shell(Some(28.0), shades.fill)
                .child(text(keycap_text(sequence)).font(font).color(ink)),
        )
}

fn listening_keycap(colors: theme::Palette, action: Action) -> El {
    let shades = capture_shades(colors.mauve);
    components::pressable(
        shades,
        keycap_shell(None, theme::alpha(colors.mauve, 0.14))
            .key(format!("help-listening-{}", action.id()))
            .role("button")
            .label(format!("{}: press a key to change it.", action.label()))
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

fn refused_keycap(colors: theme::Palette, sequence: &str) -> El {
    keycap_shell(Some(28.0), theme::alpha(colors.red, 0.12))
        .rim(colors.red)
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

#[derive(Clone, Copy)]
struct TypedField<'a> {
    state: &'a AppState,
    colors: theme::Palette,
    action: Action,
    refused: bool,
}

fn typed_field(spec: TypedField<'_>) -> El {
    let state = spec.state;
    let colors = spec.colors;
    let action = spec.action;
    let refused = spec.refused;
    let current = keymap::key(&state.options.shortcuts, action);
    let field = rune::text_input(
        &state.nav.help.draft,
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
    .h(44.0)
    .on_edit(edit_access(|state: &mut AppState| {
        &mut state.nav.help.draft
    }))
    .on_input_change(|app: &mut AppState, _tx| {
        if let Some(listening) = app.nav.help.capture.as_mut() {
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
            .h(44.0)
            .min_w(44.0)
            .pad_x(Space::GROUP)
            .rounded(Rounding::Chip)
            .items_center()
            .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                state.nav.help.capture = None;
                tx.instant();
            })
            .child(
                text("Cancel")
                    .font(TextStyle::new(12.0, 400.0))
                    .color(colors.subtext),
            ),
    )
}

fn reset_button(
    state: &AppState,
    colors: theme::Palette,
    action: Action,
) -> El {
    let style = theme::Style::new(colors, state.theme());
    components::IconButton::new(style, Tone::Ghost, &icons::UNDO)
        .sized(44.0, 13.0)
        .app(format!(
            "Reset {} to {}",
            action.label(),
            keycap_text(action.default_key())
        ))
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
    list = list.child(
        text("On the Decks screen, the arrows move between decks.")
            .w_full()
            .pad_x(Space::GROUP)
            .font(TextStyle::new(11.0, 400.0))
            .color(colors.overlay),
    );
    for (label, key) in [
        ("Next control", "Tab"),
        ("Previous control", "Shift+Tab"),
        ("Next deck", "Down"),
        ("Previous deck", "Up"),
        ("Expand deck", "Right"),
        ("Collapse deck", "Left"),
        ("Study selected deck", "Enter"),
    ] {
        list = list.child(system_row(colors, label, key));
    }
    list
}

fn system_row(colors: theme::Palette, label: &str, key: &str) -> El {
    row()
        .w_full()
        .h(44.0)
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

const BREAK: char = '\u{200b}';

const LONG_WORD: usize = 24;

const BREAK_EVERY: usize = 8;

fn breakable(detail: &str) -> String {
    detail
        .split(' ')
        .map(breakable_word)
        .collect::<Vec<_>>()
        .join(" ")
}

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

fn unused_tags_detail(tags: usize) -> String {
    match tags {
        1 => String::from("1 tag that no note uses will be deleted."),
        tags => format!("{tags} tags that no note uses will be deleted."),
    }
}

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
        Confirmation::RescheduleDeck { deck } => {
            deck_options::reschedule(state, deck);
        }
    }
}
