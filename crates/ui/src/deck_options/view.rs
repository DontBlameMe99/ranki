//! Deck options dialog layout: the scroll body, its fields, and its footer.

use rune::{El, Key, KeyEvent, TextEdit, TextStyle, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components::{self, ButtonTone},
    theme::{self, Style},
};

use super::State;
use super::close;
use super::save::{copy_preset, save};

pub(super) fn body(ui: &State, kit: &kit::Kit, colors: theme::Palette) -> El {
    col()
        .key("deck-options-scroll")
        .w_full()
        .min_h(0.0)
        .gap(theme::SPACE_RELATED)
        .child(section(colors, "Daily limits"))
        .child(daily_fields(kit, ui))
        .child(
            kit::Checkbox::new(ui.ignore_review_limit)
                .label("New cards ignore review limit")
                .on_toggle(|app: &mut AppState| {
                    let options = &mut app.deck_options;
                    options.ignore_review_limit = !options.ignore_review_limit;
                })
                .build(kit)
                .key("deck-options-ignore"),
        )
        .child(section(colors, "Learning steps"))
        .child(learning_fields(kit, ui))
        .child(section(colors, "FSRS"))
        .child(fsrs_fields(kit, ui))
}

fn daily_fields(kit: &kit::Kit, ui: &State) -> El {
    col()
        .gap(theme::SPACE_RELATED)
        .child(labeled_field(
            kit,
            "New cards/day",
            &ui.new_per_day,
            "20",
            |app: &mut AppState| &mut app.deck_options.new_per_day,
        ))
        .child(labeled_field(
            kit,
            "Reviews/day",
            &ui.reviews_per_day,
            "200",
            |app: &mut AppState| &mut app.deck_options.reviews_per_day,
        ))
        .child(labeled_field(
            kit,
            "New cards/day this deck only",
            &ui.new_limit,
            "Preset",
            |app: &mut AppState| &mut app.deck_options.new_limit,
        ))
        .child(labeled_field(
            kit,
            "Reviews/day this deck only",
            &ui.review_limit,
            "Preset",
            |app: &mut AppState| &mut app.deck_options.review_limit,
        ))
}

fn learning_fields(kit: &kit::Kit, ui: &State) -> El {
    col()
        .gap(theme::SPACE_RELATED)
        .child(labeled_field(
            kit,
            "Learning steps",
            &ui.learning_steps,
            "1m 10m",
            |app: &mut AppState| &mut app.deck_options.learning_steps,
        ))
        .child(labeled_field(
            kit,
            "Relearning steps",
            &ui.relearning_steps,
            "10m",
            |app: &mut AppState| &mut app.deck_options.relearning_steps,
        ))
}

fn fsrs_fields(kit: &kit::Kit, ui: &State) -> El {
    col()
        .gap(theme::SPACE_RELATED)
        .child(labeled_field(
            kit,
            "Desired retention (preset)",
            &ui.desired_retention,
            "0.9",
            |app: &mut AppState| &mut app.deck_options.desired_retention,
        ))
        .child(labeled_field(
            kit,
            "Desired retention (this deck only)",
            &ui.desired_retention_override,
            "Preset",
            |app: &mut AppState| {
                &mut app.deck_options.desired_retention_override
            },
        ))
}

pub(super) fn footer(style: Style) -> El {
    row()
        .w_full()
        .flex_wrap()
        .justify_end()
        .gap(theme::SPACE_RELATED)
        .child(
            components::dialog_button(
                style,
                ButtonTone::Neutral,
                "deck-options-copy",
                "Copy preset for this deck",
                None,
            )
            .on_press_tx(|app: &mut AppState, _tx: &mut Tx| copy_preset(app)),
        )
        .child(
            components::dialog_button(
                style,
                ButtonTone::Neutral,
                "deck-options-cancel",
                "Cancel",
                None,
            )
            .on_press_tx(|app: &mut AppState, _tx: &mut Tx| close(app)),
        )
        .child(
            components::dialog_button(
                style,
                ButtonTone::Primary,
                "deck-options-save",
                "Save",
                None,
            )
            .on_press_tx(|app: &mut AppState, _tx: &mut Tx| save(app)),
        )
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

fn section(colors: theme::Palette, label: &'static str) -> El {
    text(label)
        .font(TextStyle::new(13.0, 700.0))
        .color(colors.mauve)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one field needs a label, value, placeholder and state accessor"
)]
fn labeled_field<F>(
    kit: &kit::Kit,
    label: &'static str,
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
}
