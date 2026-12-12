//! The blocking sync-conflict dialog.

use rune::{Cx, El, Tx, col, text};

use crate::{
    app::State as AppState,
    components::{self, Tone},
    icons,
    theme::{self, Pad, Space, TEXT_CAPTION},
};

use super::actions::{cancel_sync, resolve_conflict, sign_out};

/// The conflict dialog. It draws above every other layer while a conflict
/// waits, and closing it does nothing: the user picks a copy first.
pub(super) fn overlays(
    state: &AppState,
    cx: &Cx<AppState>,
    layer: &mut Vec<El>,
) {
    if state.sync.conflict.is_none() {
        return;
    }
    let colors = state.colors();
    let style = theme::Style::new(colors, state.theme());
    let kit = state.kit();
    let (width, height, mobile) =
        components::dialog_size(state, cx, 460.0, 420.0);
    let dialog = components::Modal::new(
        "sync-conflict",
        "Sync conflict",
        width,
        height,
        body(state, style),
        |_state: &mut AppState| {},
    )
    .close_button(false)
    .fit()
    .inset_if_mobile(mobile)
    .footer(footer(state, style));
    layer.push(dialog.build(style, &kit));
}

/// The dialog subtext, one short sentence like every other dialog here.
const fn detail() -> &'static str {
    "AnkiWeb and this device differ. One replaces the other."
}

fn body(state: &AppState, style: theme::Style) -> El {
    let colors = style.colors;
    let mut body = col()
        .w_full()
        .gap_by(Space::RELATED)
        .focusable(true)
        .autofocus()
        .child(
            text(detail())
                .font(TEXT_CAPTION)
                .color(colors.subtext)
                .wrap(),
        );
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
        let label = if state.sync.cancelling {
            String::from("Cancelling...")
        } else {
            format!("{}...", activity.label())
        };
        body = body.child(text(label).font(TEXT_CAPTION).color(colors.text));
    }
    body
}

/// The two copies as equal choices: neither starts out emphasized as primary, and
/// neither takes the keyboard default focus.
fn footer(state: &AppState, style: theme::Style) -> El {
    if state.sync.running.is_some() {
        if state.sync.cancelling {
            return components::modal_actions(Vec::new());
        }
        let cancel = components::dialog_button(
            style,
            Tone::Ghost,
            &icons::X,
            "sync-cancel",
            "Cancel sync",
            None,
        )
        .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
            cancel_sync(state);
        });
        return components::modal_actions(vec![cancel]);
    }
    // A rejected key fails both choices the same way, so signing out to a
    // fresh sign-in replaces them until the key is replaced.
    if state.sync.auto_disabled {
        let sign_out_button = components::dialog_button(
            style,
            Tone::Neutral,
            &icons::LOG_OUT,
            "sync-sign-out",
            "Sign out",
            None,
        )
        .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
            sign_out(state);
        });
        return components::modal_actions(vec![sign_out_button]);
    }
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
    let buttons = vec![use_ankivweb, use_device];
    if state.width <= 560.0 {
        col()
            .w_full()
            .items_end()
            .gap_by(Space::GROUP)
            .children(buttons)
    } else {
        components::modal_actions(buttons)
    }
}
