use rune::{Cx, El, Tx, col, text};

use crate::{
    app::State as AppState,
    components::{self, Tone},
    icons,
    theme::{self, Pad, Space, TEXT_CAPTION},
};

use super::actions::{cancel_sync, resolve_conflict, sign_out};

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
    let (width, height, mobile) = components::dialog_size(
        state,
        cx,
        components::DialogBounds {
            max_width: 460.0,
            max_height: 420.0,
        },
    );
    let dialog = components::Modal::new(
        "sync-conflict",
        "Sync conflict",
        |_state: &mut AppState| {},
    )
    .size(width, height)
    .body(body(state, style))
    .close_button(false)
    .fit()
    .inset_if_mobile(mobile)
    .footer(footer(state, style));
    layer.extend(dialog.build(style, &kit));
}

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
        let label = if state.sync.cancelling() {
            String::from("Cancelling...")
        } else {
            format!("{}...", activity.label())
        };
        body = body.child(text(label).font(TEXT_CAPTION).color(colors.text));
    }
    body
}

fn footer(state: &AppState, style: theme::Style) -> El {
    if state.sync.running.is_some() {
        if state.sync.cancelling() {
            return components::modal_actions(Vec::new());
        }
        let cancel = components::Button::new(style, Tone::Ghost, &icons::X)
            .key("sync-cancel")
            .build::<AppState>("Cancel sync")
            .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                cancel_sync(state);
            });
        return components::modal_actions(vec![cancel]);
    }
    if state.sync.auto_disabled() {
        let sign_out_button =
            components::Button::new(style, Tone::Neutral, &icons::LOG_OUT)
                .key("sync-sign-out")
                .build::<AppState>("Sign out")
                .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                    sign_out(state);
                });
        return components::modal_actions(vec![sign_out_button]);
    }
    let use_ankivweb =
        components::Button::new(style, Tone::Neutral, &icons::DOWNLOAD)
            .key("sync-use-ankivweb")
            .build::<AppState>("Use AnkiWeb copy")
            .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                resolve_conflict(state, false, tx);
            });
    let use_device =
        components::Button::new(style, Tone::Neutral, &icons::UPLOAD)
            .key("sync-use-device")
            .build::<AppState>("Use this device copy")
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
