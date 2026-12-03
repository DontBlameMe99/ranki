//! The confirmation dialog, the help sheet, and the rail's resize tooltip.

use ranki_model::Rating;
use rune::{Cx, El, ScrollSpec, TextStyle, Tx, col, el, row, text};
use rune_kit::{Dialog, ScrollBar, ScrollBarStyle};

use crate::{
    app::{
        Confirmation, State as AppState, UiAction, dispatch, display_answer_key,
    },
    browse,
    components::{self, ButtonTone, icon_button},
    decks, icons, theme,
};

/// Dialogs and sheets owned by the shell.
pub fn overlays(state: &AppState, cx: &Cx<AppState>, layer: &mut Vec<El>) {
    divider_tooltip(state, layer);
    confirmation_dialog(state, layer);
    help_dialog(state, cx, layer);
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
    let cancel = components::dialog_button(
        style,
        ButtonTone::Neutral,
        "confirm-cancel",
        "Cancel",
        hints.then_some("Esc"),
    )
    .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
        dispatch(state, UiAction::CancelDialog, tx);
    });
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
        .gap(theme::SPACE_GROUP)
        .justify_end()
        .px(theme::SPACE_SECTION)
        .pb(theme::SPACE_SECTION)
        .child(cancel)
        .child(accept_button);
    Dialog::new("confirm", title)
        .description(detail)
        .width((state.width - 32.0).clamp(0.0, 420.0))
        .fit()
        .open(true)
        .click_outside(false)
        .on_close(|app: &mut AppState| {
            app.confirmation = None;
        })
        .child(actions)
        .build(&kit, layer);
}

#[expect(
    clippy::too_many_lines,
    reason = "the help sheet owns its rows, buttons, and root height"
)]
fn help_dialog(state: &AppState, cx: &Cx<AppState>, layer: &mut Vec<El>) {
    if !state.help_open {
        return;
    }
    let colors = state.colors();
    let kit = state.kit();
    let style = theme::Style::new(colors, state.theme());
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
        .gap(theme::SPACE_GROUP)
        .scroll(ScrollSpec::default())
        .children(help_rows_el(help_rows(state), colors))
        .scroll_bar_styled(ScrollBarStyle::from_kit(&kit));
    let close = components::dialog_button(
        style,
        ButtonTone::Neutral,
        "help-close",
        "Close",
        None,
    )
    .autofocus()
    .on_press_tx(|app: &mut AppState, tx: &mut Tx| {
        dispatch(app, UiAction::CancelDialog, tx);
    });
    let dismiss = icon_button(
        "help-dismiss",
        &icons::X,
        24.0,
        16.0,
        colors.subtext,
        colors.surface0,
    )
    .label("Close")
    .help("Close")
    .on_press_tx(|app: &mut AppState, tx: &mut Tx| {
        dispatch(app, UiAction::CancelDialog, tx);
    });
    let mut panel = col()
        .key("help-modal")
        .role("dialog")
        .label("Keyboard")
        .w((state.width - 32.0).clamp(0.0, 560.0))
        .h(height)
        .gap(theme::SPACE_GROUP)
        .padding(theme::SPACE_SECTION)
        .radius(18.0)
        .fill(colors.mantle)
        .border(1.0, colors.surface0)
        .modal(false, |app: &mut AppState| app.help_open = false)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    text("Keyboard")
                        .font(TextStyle::new(14.0, 700.0))
                        .color(colors.text),
                )
                .child(dismiss),
        )
        .child(rows)
        .child(row().justify_end().child(close));
    if mobile {
        panel = panel.mb(theme::MOBILE_NAV_HEIGHT);
    }

    let scrim = components::modal_scrim("help-scrim", colors).on_press_tx(
        |app: &mut AppState, _tx: &mut Tx| {
            app.help_open = false;
        },
    );
    layer.push(components::modal_layer("help-layer", scrim, panel));
}

/// Rows with a computed key leave theirs empty: `help_rows` fills the grade
/// row and the suspend and bury rows from `[study]`.
const HELP_ROWS: [(&str, &str); 19] = [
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
        .gap(theme::SPACE_GROUP)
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
        Confirmation::Reload => state.reload_collection(),
    }
}
