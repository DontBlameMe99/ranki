//! The sync card: sign-in form, progress pill, conflict choice, and auto sync.

use crate::components::Tip;
use rune::{Color, Cursor, Cx, El, TextEdit, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::{self, State as AppState, UiAction},
    components::{self, Tone},
    icons,
    settings::widgets,
    sync::State as SyncState,
    theme::{self, Palette, Style, TEXT_CAPTION, TEXT_LABEL, text_style},
};

use super::SyncActivity;
use super::actions::{resolve_conflict, sign_in, sign_out, start_sync};
use crate::app::now_secs;
use crate::theme::Pad;
use crate::theme::Space;

pub fn view(state: &AppState, _cx: &mut Cx<AppState>) -> El {
    let colors = state.colors();
    let style = Style::new(colors, state.theme());
    let kit = widgets::card_kit(state);
    let sync = &state.sync;
    let compact = state.width <= 860.0;

    let header = if sync.signed_in && !sync.busy() {
        let sign_out_button = widgets::button(
            "sync-sign-out",
            &icons::LOG_OUT,
            "Sign out",
            Tone::Ghost,
            style,
            None,
            None,
            |s: &mut AppState, _tx: &mut Tx| sign_out(s),
        );
        components::card_header(
            colors,
            &icons::REFRESH_CW,
            "AnkiWeb sync",
            Some(sign_out_button),
        )
    } else {
        components::card_header(
            colors,
            &icons::REFRESH_CW,
            "AnkiWeb sync",
            None,
        )
    };

    let mut children = vec![header, sync_body(state, style, &kit, compact)];
    if let Some(error) = sync.error.as_deref()
        && !sync.busy()
    {
        children.push(
            col()
                .pad_x(Space::units(7))
                .pad_b(Space::GROUP)
                .child(status_line(error, colors.red)),
        );
    }
    widgets::card(colors, "settings-sync", "AnkiWeb sync", children)
}

/// Short age of a stored sync timestamp, for the panel and status text.
#[expect(
    clippy::integer_division,
    reason = "status labels bucket whole hours and days"
)]
pub fn relative_time(now: i64, timestamp: i64) -> String {
    let elapsed = now.saturating_sub(timestamp).max(0);
    if elapsed < 60 {
        return String::from("just now");
    }
    if elapsed < 3_600 {
        let seconds = i32::try_from(elapsed).unwrap_or(i32::MAX);
        return format!(
            "{} ago",
            theme::interval_label(seconds.saturating_neg())
        );
    }
    if elapsed < 86_400 {
        return format!("{}h ago", elapsed / 3_600);
    }
    let days = i32::try_from(elapsed / 86_400).unwrap_or(i32::MAX);
    format!("{} ago", theme::interval_label(days))
}

#[expect(
    clippy::too_many_arguments,
    reason = "the sync body is keyed by state, appearance, kit, and wrapping mode"
)]
fn sync_body(
    state: &AppState,
    style: Style,
    kit: &kit::Kit,
    compact: bool,
) -> El {
    let colors = style.colors;
    let sync = &state.sync;

    // A sign-in form or a conflict choice replaces these rows, so a running
    // one keeps its own step on screen instead.
    if let Some(activity) = sync.running
        && (!sync.signed_in || sync.conflict.is_some())
    {
        return col()
            .pad_b(widgets::ROW_PADDING_Y)
            .child(activity_pill(activity, colors));
    }
    if !sync.signed_in {
        return sign_in_body(sync, style, kit);
    }
    if let Some(reason) = sync.conflict.as_deref() {
        return conflict_body(reason, style);
    }

    // The media refresh runs on after the collection sync lands, so the stamp
    // takes over as soon as the collection is in step.
    let syncing = sync
        .running
        .is_some_and(|activity| activity != SyncActivity::DownloadingMedia);
    let status = if syncing {
        String::from("Syncing...")
    } else {
        sync.last_success.map_or_else(
            || String::from("Not synced yet"),
            |stamp| format!("Last synced {}", relative_time(now_secs(), stamp)),
        )
    };
    let last_label = row()
        .items_center()
        .child(text(status).font(TEXT_LABEL).color(colors.text));
    let sync_now = widgets::button(
        "sync-now",
        &icons::REFRESH_CW,
        "Sync now",
        Tone::Primary,
        style,
        None,
        None,
        |s: &mut AppState, tx: &mut Tx| start_sync(s, false, None, tx),
    );
    let auto_sync =
        kit::Switch::new(state.options.sync.auto && !sync.auto_disabled)
            .label("Auto sync")
            .hide_label()
            .on_toggle_tx(|s: &mut AppState, tx: &mut Tx| {
                app::dispatch(s, UiAction::ToggleAutoSync, tx);
            })
            .build(kit)
            .cursor(Cursor::Pointer)
            .key("sync-auto");

    col()
        .child(widgets::row_shell(compact, last_label, sync_now, colors))
        .child(widgets::setting_row(
            compact,
            "Auto sync",
            Some("Keep this collection up to date automatically."),
            auto_sync,
            colors,
        ))
}

/// The panel before an `AnkiWeb` sign-in: the two fields and the button.
fn sign_in_body(sync: &SyncState, style: Style, kit: &kit::Kit) -> El {
    let colors = style.colors;
    col()
        .gap_by(Space::BLOCK)
        .pad_b(widgets::ROW_PADDING_Y)
        .child(widgets::note(
            "Sign in to keep this collection in step with AnkiWeb.",
            colors,
            0.0,
        ))
        .child(input_field(
            "Username",
            "The email address for your AnkiWeb account.",
            &sync.username,
            false,
            kit,
            colors,
        ))
        .child(input_field(
            "Password",
            "Your AnkiWeb password. It signs you in and is not saved.",
            &sync.password,
            true,
            kit,
            colors,
        ))
        .child(widgets::button(
            "sync-sign-in",
            &icons::LOG_IN,
            "Sign in",
            Tone::Primary,
            style,
            None,
            None,
            |s: &mut AppState, tx: &mut Tx| sign_in(s, tx),
        ))
}

fn status_line(message: impl Into<String>, color: Color) -> El {
    text(message).font(TEXT_CAPTION).color(color).wrap()
}

#[expect(
    clippy::too_many_arguments,
    reason = "a text field is defined by its label, help, edit buffer, secrecy, and kit"
)]
fn input_field(
    label: &'static str,
    help: &'static str,
    edit: &TextEdit,
    secure: bool,
    kit: &kit::Kit,
    colors: Palette,
) -> El {
    let mut input = kit::TextInput::new(edit)
        .label(label)
        .placeholder(if secure {
            "AnkiWeb password"
        } else {
            "AnkiWeb username"
        })
        .width(None)
        .on_edit(move |s: &mut AppState| {
            if secure {
                &mut s.sync.password
            } else {
                &mut s.sync.username
            }
        });
    if secure {
        // The hint is what offers a saved login to the password manager: an email-shaped field
        // alone gives it nothing to fill.
        input = input.secure().autofill(rune::Autofill::CurrentPassword);
    } else {
        input = input
            .input_mode(rune::InputMode::Email)
            .autofill(rune::Autofill::Username);
    }
    let field = components::text_field(
        kit::Field::new()
            .label(label)
            .control(input.build(kit))
            .build(kit),
    )
    .tip(help);
    if components::pointer::shows_help() {
        // A finger cannot hover the field, so its hint sits beside it in a
        // target a tap opens.
        row()
            .items_start()
            .gap_by(Space::GROUP)
            .child(field.grow(1.0).min_w(0.0))
            .child(
                components::help_target(
                    colors,
                    format!("sync-{label}-help"),
                    help,
                )
                .margin_t(Space::INLINE),
            )
    } else {
        field
    }
}

fn activity_pill(activity: SyncActivity, colors: Palette) -> El {
    row()
        .key("sync-panel-activity")
        .items_center()
        .gap_by(Space::GROUP)
        .child(components::status_dot(colors.mauve, 0.0))
        .child(
            text(format!("{}...", activity.label()))
                .font(TEXT_CAPTION)
                .color(colors.text),
        )
}

fn conflict_body(reason: &str, style: Style) -> El {
    let colors = style.colors;
    let heading = row()
        .items_center()
        .gap_by(Space::GROUP)
        .child(components::status_dot(colors.peach, 0.0))
        .child(
            text("Sync conflict")
                .font(text_style(14.0, 600.0))
                .color(colors.text),
        );
    let keep_remote = widgets::button(
        "sync-keep-remote",
        &icons::DOWNLOAD,
        "Keep remote",
        Tone::Primary,
        style,
        None,
        None,
        |s: &mut AppState, tx: &mut Tx| {
            resolve_conflict(s, false, tx);
        },
    );
    let keep_local = widgets::button(
        "sync-keep-local",
        &icons::UPLOAD,
        "Keep local",
        Tone::Neutral,
        style,
        None,
        None,
        |s: &mut AppState, tx: &mut Tx| {
            resolve_conflict(s, true, tx);
        },
    );

    col()
        .gap_by(Space::RELATED)
        .pad_b(widgets::ROW_PADDING_Y)
        .child(heading)
        .child(status_line(capitalized(reason), colors.text))
        .child(widgets::note(
            "Choose the copy to keep. The other one is replaced.",
            colors,
            0.0,
        ))
        .child(
            row()
                .gap_by(Space::RELATED)
                .child(keep_remote)
                .child(keep_local),
        )
}

fn capitalized(reason: &str) -> String {
    let mut characters = reason.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}
