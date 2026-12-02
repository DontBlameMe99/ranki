//! Deck options dialog layout: the scroll body, its fields, and its footer.

use rune::{El, Key, KeyEvent, TextEdit, TextStyle, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components::{self, ButtonTone},
    theme::{self, Style},
};

use super::State;
use super::chart;
use super::close;
use super::save::save;

#[expect(
    clippy::too_many_arguments,
    reason = "the body needs the form state, kit, palette and panel width"
)]
pub(super) fn body(
    ui: &State,
    kit: &kit::Kit,
    colors: theme::Palette,
    width: f32,
) -> El {
    col()
        .key("deck-options-scroll")
        .w_full()
        .min_h(0.0)
        .gap(theme::SPACE_RELATED)
        .child(section(
            colors,
            "Daily limits",
            "How many cards this deck gives you each day.",
        ))
        .child(daily_fields(kit, ui))
        .child(section(
            colors,
            "Learning steps",
            "How long a card waits between answers while you are still learning it.",
        ))
        .child(learning_fields(kit, ui))
        .child(section(
            colors,
            "FSRS",
            "Free Spaced Repetition Scheduler. It picks each card's next interval from your answers.",
        ))
        .child(fsrs_fields(kit, ui, colors, width))
}

fn daily_fields(kit: &kit::Kit, ui: &State) -> El {
    col()
        .gap(theme::SPACE_RELATED)
        .child(labeled_field(
            kit,
            "New cards/day",
            "Cards this deck introduces each day. A new card turns into a review card once you learn it.",
            &ui.new_per_day,
            "20",
            |app: &mut AppState| &mut app.deck_options.new_per_day,
        ))
        .child(labeled_field(
            kit,
            "Reviews/day",
            "The most review cards this deck shows in a day. The rest wait for tomorrow.",
            &ui.reviews_per_day,
            "200",
            |app: &mut AppState| &mut app.deck_options.reviews_per_day,
        ))
}

fn learning_fields(kit: &kit::Kit, ui: &State) -> El {
    col()
        .gap(theme::SPACE_RELATED)
        .child(labeled_field(
            kit,
            "Learning steps",
            "Waits for a new card, as in 1m 10m: a minute, then ten. The last step graduates the card.",
            &ui.learning_steps,
            "1m 10m",
            |app: &mut AppState| &mut app.deck_options.learning_steps,
        ))
        .child(labeled_field(
            kit,
            "Relearning steps",
            "Waits for a card you forgot after it graduated. 10m brings it back ten minutes later.",
            &ui.relearning_steps,
            "10m",
            |app: &mut AppState| &mut app.deck_options.relearning_steps,
        ))
}

#[expect(
    clippy::too_many_arguments,
    reason = "the FSRS section needs the kit, state, palette and width"
)]
fn fsrs_fields(
    kit: &kit::Kit,
    ui: &State,
    colors: theme::Palette,
    width: f32,
) -> El {
    col()
        .gap(theme::SPACE_RELATED)
        .child(labeled_field(
            kit,
            "Desired retention",
            "The share of due cards you want to remember, as in 0.9 for nine in ten. Higher means shorter intervals and more reviews.",
            &ui.desired_retention,
            "0.9",
            |app: &mut AppState| &mut app.deck_options.desired_retention,
        ))
        .child(chart::estimate(ui, colors, width))
}

pub(super) fn footer(style: Style, narrow: bool) -> El {
    let cancel = components::dialog_button(
        style,
        ButtonTone::Neutral,
        "deck-options-cancel",
        "Cancel",
        None,
    )
    .on_press_tx(|app: &mut AppState, _tx: &mut Tx| close(app));
    let save = components::dialog_button(
        style,
        ButtonTone::Primary,
        "deck-options-save",
        "Save",
        None,
    )
    .on_press_tx(|app: &mut AppState, _tx: &mut Tx| save(app));
    if narrow {
        col()
            .w_full()
            .gap(theme::SPACE_RELATED)
            .child(row().justify_end().child(cancel))
            .child(row().justify_end().child(save))
    } else {
        row()
            .w_full()
            .flex_wrap()
            .justify_end()
            .gap(theme::SPACE_RELATED)
            .child(cancel)
            .child(save)
    }
}

#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "only dialog keys are consumed; every other key continues"
)]
pub(super) fn key_preview(
    app: &mut AppState,
    event: &KeyEvent,
    _tx: &mut Tx,
) -> bool {
    match event.key {
        Key::Escape => {
            close(app);
            true
        }
        Key::Enter => {
            save(app);
            true
        }
        _ => false,
    }
}

fn section(
    colors: theme::Palette,
    label: &'static str,
    help: &'static str,
) -> El {
    text(label)
        .font(TextStyle::new(13.0, 700.0))
        .color(colors.mauve)
        .help(help)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one field needs a label, help, value, placeholder and state accessor"
)]
fn labeled_field<F>(
    kit: &kit::Kit,
    label: &'static str,
    help: &'static str,
    edit: &TextEdit,
    placeholder: &'static str,
    access: F,
) -> El
where
    F: for<'a> Fn(&'a mut AppState) -> &'a mut TextEdit + 'static,
{
    kit::Field::new()
        .label(label)
        .control(
            kit::TextInput::new(edit)
                .label(label)
                .placeholder(placeholder)
                .width(None)
                .on_edit(access)
                .build(kit),
        )
        .build(kit)
        .help(help)
}
