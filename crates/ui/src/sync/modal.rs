//! The blocking sync-conflict dialog, and the running or failed sync status
//! the rail and the phone tab bar show outside Settings.

use rune::{Cx, El, Tx, col, row, text};
use rune_kit::Dialog;

use crate::{
    app::{State as AppState, View},
    components::{self, Tip, Tone},
    icons,
    theme::{self, Pad, Space, TEXT_CAPTION, text_style},
};

use super::SyncActivity;
use super::actions::{cancel_sync, resolve_conflict, start_sync};

/// The conflict dialog. It draws above every other layer while a conflict
/// waits, and closing it does nothing: the user picks a copy first.
pub(super) fn overlays(
    state: &AppState,
    _cx: &mut Cx<AppState>,
    layer: &mut Vec<El>,
) {
    let Some(reason) = state.sync.conflict.as_deref() else {
        return;
    };
    let colors = state.colors();
    let style = theme::Style::new(colors, state.theme());
    let kit = state.kit();
    let body = body(state, style);
    Dialog::new("sync-conflict", "Sync conflict")
        .preserve_focus_on_body_press(false)
        .description(detail(state, reason))
        .width((state.width - 32.0).clamp(0.0, 420.0))
        .fit()
        .open(true)
        .close_button(false)
        .click_outside(false)
        .close_disabled(true)
        .on_close(|_state: &mut AppState| {})
        .child(body)
        .build(&kit, layer);
}

/// The dialog wording: two whole copies, one replaces the other, and what
/// the choice does to the screen underneath when it is a study or an edit.
fn detail(state: &AppState, reason: &str) -> String {
    let mut detail = format!(
        "This device and AnkiWeb have different copies: {}. \
         Choose one whole copy to keep. The other copy will be replaced \
         by the copy you choose.",
        capitalized(reason)
    );
    match state.view {
        View::Review => detail.push_str(
            " Choosing the AnkiWeb copy ends this study session. \
             Choosing this device copy keeps it.",
        ),
        View::AddCard => detail.push_str(
            " Choosing the AnkiWeb copy discards what you are editing. \
             Choosing this device copy keeps your place here.",
        ),
        View::Decks
        | View::Browse
        | View::Settings
        | View::Statistics
        | View::NoteTypes
        | View::Tags => {}
    }
    detail
}

fn capitalized(reason: &str) -> String {
    let mut characters = reason.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}

fn body(state: &AppState, style: theme::Style) -> El {
    let colors = style.colors;
    let mut body = col()
        .w_full()
        .gap_by(Space::RELATED)
        .focusable(true)
        .autofocus();
    if !state.sync.busy()
        && let Some(error) = state.sync.error.as_deref()
    {
        body = body.child(
            text(error.to_owned())
                .font(TEXT_CAPTION)
                .color(colors.red)
                .wrap(),
        );
    }
    if let Some(activity) = state.sync.running {
        return body.child(progress(state, style, activity));
    }
    body.child(choice_actions(style))
}

/// The two copies as equal choices: neither starts out emphasized as primary, and
/// neither takes the keyboard default focus.
fn choice_actions(style: theme::Style) -> El {
    let use_ankivweb = components::dialog_button(
        style,
        Tone::Neutral,
        &icons::DOWNLOAD,
        "sync-use-ankivweb",
        "Use AnkiWeb copy",
        None,
    )
    .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
        resolve_conflict(state, false, tx);
    });
    let use_device = components::dialog_button(
        style,
        Tone::Neutral,
        &icons::UPLOAD,
        "sync-use-device",
        "Use this device copy",
        None,
    )
    .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
        resolve_conflict(state, true, tx);
    });
    row()
        .w_full()
        .flex_wrap()
        .justify_end()
        .gap_by(Space::GROUP)
        .child(use_ankivweb)
        .child(use_device)
}

/// The row shown while the chosen copy replaces the other.
fn progress(
    state: &AppState,
    style: theme::Style,
    activity: SyncActivity,
) -> El {
    let colors = style.colors;
    let label = if state.sync.cancelling {
        String::from("Cancelling...")
    } else {
        format!("{}...", activity.label())
    };
    let mut line = row()
        .w_full()
        .items_center()
        .gap_by(Space::GROUP)
        .child(text(label).font(TEXT_CAPTION).color(colors.text));
    if !state.sync.cancelling {
        line = line.child(
            components::dialog_button(
                style,
                Tone::Ghost,
                &icons::X,
                "sync-cancel",
                "Cancel sync",
                None,
            )
            .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                cancel_sync(state);
            }),
        );
    }
    line
}

/// The icon-only actions the collapsed rail stacks under the dot.
#[derive(Clone, Copy)]
enum CompactAction {
    None,
    Cancel,
    RetryAndDismiss,
}

struct StatusParts {
    dot: rune::Color,
    label: String,
    buttons: Vec<El>,
    compact: CompactAction,
}

fn cancel_pressed(state: &mut AppState, _tx: &mut Tx) {
    cancel_sync(state);
}

fn retry_pressed(state: &mut AppState, tx: &mut Tx) {
    start_sync(state, false, None, tx);
}

fn dismiss_pressed(state: &mut AppState, _tx: &mut Tx) {
    state.sync.error = None;
}

/// What the global status says and offers, when a sync is running, failed,
/// or waiting on a conflict choice.
fn status_parts(state: &AppState, style: theme::Style) -> Option<StatusParts> {
    let colors = style.colors;
    if let Some(activity) = state.sync.running {
        let label = if state.sync.cancelling {
            String::from("Cancelling sync")
        } else {
            format!("{}...", activity.short_label())
        };
        let buttons = if state.sync.cancelling {
            Vec::new()
        } else {
            vec![
                components::button(style, Tone::Ghost, &icons::X, "Cancel")
                    .key("sync-status-cancel")
                    .on_press_tx(cancel_pressed),
            ]
        };
        return Some(StatusParts {
            dot: colors.mauve,
            label,
            buttons,
            compact: if state.sync.cancelling {
                CompactAction::None
            } else {
                CompactAction::Cancel
            },
        });
    }
    if let Some(error) = state.sync.error.clone() {
        let retry = components::button(
            style,
            Tone::Neutral,
            &icons::REFRESH_CW,
            "Retry",
        )
        .key("sync-status-retry")
        .on_press_tx(retry_pressed);
        let dismiss =
            components::icon_button(style, Tone::Ghost, &icons::X, "Dismiss")
                .key("sync-status-dismiss")
                .on_press_tx(dismiss_pressed);
        return Some(StatusParts {
            dot: colors.red,
            label: error,
            buttons: vec![retry, dismiss],
            compact: CompactAction::RetryAndDismiss,
        });
    }
    state.sync.conflict.as_ref().map(|_| StatusParts {
        dot: colors.peach,
        label: String::from("Sync conflict"),
        buttons: Vec::new(),
        compact: CompactAction::None,
    })
}

/// The collapsed rail form: the dot plus icon-only actions, stacked in the
/// glyph column so Cancel and Retry stay reachable at narrow widths.
fn compact_status(state: &AppState, parts: &StatusParts) -> El {
    let style = theme::Style::new(state.colors(), state.theme());
    let mut stack = col()
        .key("sync-status-rail")
        .w_full()
        .items_center()
        .gap_by(Space::INLINE)
        .child(components::status_dot(parts.dot, 0.0).tip(parts.label.clone()));
    let icon = |glyph: &'static rune::Icon, label: &'static str| {
        ranki_components::icon_button_sized::<AppState>(
            style,
            Tone::Ghost,
            glyph,
            22.0,
            13.0,
            label,
        )
    };
    match parts.compact {
        CompactAction::None => {}
        CompactAction::Cancel => {
            stack = stack.child(
                icon(&icons::X, "Cancel sync")
                    .key("sync-status-cancel-compact")
                    .on_press_tx(cancel_pressed),
            );
        }
        CompactAction::RetryAndDismiss => {
            stack = stack
                .child(
                    icon(&icons::REFRESH_CW, "Retry sync")
                        .key("sync-status-retry-compact")
                        .on_press_tx(retry_pressed),
                )
                .child(
                    icon(&icons::X, "Dismiss sync error")
                        .key("sync-status-dismiss-compact")
                        .on_press_tx(dismiss_pressed),
                );
        }
    }
    stack
}

/// The sync status row at the foot of the desktop rail. A collapsed rail
/// keeps only the dot, with the words in its tooltip.
#[must_use]
pub fn rail_status(state: &AppState, compact: bool) -> El {
    let colors = state.colors();
    let style = theme::Style::new(colors, state.theme());
    let Some(parts) = status_parts(state, style) else {
        return row();
    };
    if compact {
        return compact_status(state, &parts);
    }
    row()
        .key("sync-status-rail")
        .w_full()
        .items_center()
        .gap_by(Space::GROUP)
        .child(components::status_dot(parts.dot, 0.0))
        .child(
            text(parts.label.clone())
                .font(text_style(12.0, 400.0))
                .color(colors.text)
                .truncate()
                .help_when_truncated(parts.label)
                .grow(1.0)
                .min_w(0.0),
        )
        .children(parts.buttons)
}

/// The sync status strip above the phone tab bar.
#[must_use]
pub fn tab_strip(state: &AppState) -> Option<El> {
    let colors = state.colors();
    let style = theme::Style::new(colors, state.theme());
    let StatusParts {
        dot,
        label,
        buttons,
        ..
    } = status_parts(state, style)?;
    Some(
        row()
            .key("sync-status-strip")
            .w_full()
            .items_center()
            .gap_by(Space::GROUP)
            .pad_x(Space::GROUP)
            .h(44.0)
            .fill(colors.crust)
            .child(components::status_dot(dot, 0.0))
            .child(
                text(label.clone())
                    .font(text_style(12.0, 400.0))
                    .color(colors.text)
                    .truncate()
                    .help_when_truncated(label)
                    .grow(1.0)
                    .min_w(0.0),
            )
            .children(buttons),
    )
}
