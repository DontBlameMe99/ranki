//! Deck options dialog layout: the scroll body, its fields, and its footer.

use rune::{El, TextStyle, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components::{self, Tone},
    icons,
    theme::{self, Style},
};

use super::State;
use super::chart;
use super::save::save;
use crate::theme::Pad;
use crate::theme::Space;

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
        .gap_by(Space::RELATED)
        .child(section(
            colors,
            "Daily limits",
            None,
        ))
        .child(daily_fields(kit, ui, colors))
        .child(section(
            colors,
            "Learning steps",
            Some("How long a card waits between answers while you are still learning it."),
        ))
        .child(learning_fields(kit, ui, colors))
        .child(section(
            colors,
            "FSRS",
            Some("Free Spaced Repetition Scheduler, which picks each card's next interval."),
        ))
        .child(fsrs_fields(kit, ui, colors, width))
}

fn daily_fields(kit: &kit::Kit, ui: &State, colors: theme::Palette) -> El {
    col()
        .gap_by(Space::RELATED)
        .child(
            components::LabelledField::new(
                kit,
                "New cards/day",
                &ui.new_per_day,
            )
            .colors(colors)
            .help(
                "Cards this deck introduces each day. They become reviews \
                     once you learn them.",
            )
            .placeholder("20")
            .on_edit(|app: &mut AppState| &mut app.deck_options.new_per_day)
            .build(),
        )
        .child(
            components::LabelledField::new(
                kit,
                "Reviews/day",
                &ui.reviews_per_day,
            )
            .colors(colors)
            .help(
                "The most review cards this deck shows in a day. The rest \
                     wait for tomorrow.",
            )
            .placeholder("200")
            .on_edit(|app: &mut AppState| &mut app.deck_options.reviews_per_day)
            .build(),
        )
}

fn learning_fields(kit: &kit::Kit, ui: &State, colors: theme::Palette) -> El {
    col()
        .gap_by(Space::RELATED)
        .child(
            components::LabelledField::new(kit, "Learning steps", &ui.learning_steps)
                .colors(colors)
                .help(
                    "Waits for a new card, as in 1m 10m. The last step \
                     graduates the card.",
                )
                .placeholder("1m 10m")
                .on_edit(|app: &mut AppState| &mut app.deck_options.learning_steps)
                .build(),
        )
        .child(
            components::LabelledField::new(kit, "Relearning steps", &ui.relearning_steps)
                .colors(colors)
                .help("Waits for a forgotten card. 10m brings it back ten minutes later.")
                .placeholder("10m")
                .on_edit(|app: &mut AppState| &mut app.deck_options.relearning_steps)
                .build(),
        )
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
        .gap_by(Space::RELATED)
        .child(
            components::LabelledField::new(
                kit,
                "Desired retention",
                &ui.desired_retention,
            )
            .colors(colors)
            .help(
                "The share of due cards you want to remember. Higher means \
                     shorter intervals and more reviews.",
            )
            .placeholder("0.9")
            .on_edit(|app: &mut AppState| {
                &mut app.deck_options.desired_retention
            })
            .build(),
        )
        .child(chart::estimate(ui, colors, width))
}

pub(super) fn footer(style: Style) -> El {
    let save = components::dialog_button(
        style,
        Tone::Primary,
        &icons::SAVE,
        "deck-options-save",
        "Save",
        None,
    )
    .on_press_tx(|app: &mut AppState, _tx: &mut Tx| save(app));
    row()
        .w_full()
        .flex_wrap()
        .justify_end()
        .gap_by(Space::RELATED)
        .child(save)
}

fn section(
    colors: theme::Palette,
    label: &'static str,
    help: Option<&'static str>,
) -> El {
    let title = text(label)
        .font(TextStyle::new(13.0, 700.0))
        .color(colors.mauve);
    let titled = match help {
        Some(words) => title.help(words),
        None => title,
    };
    match help {
        // A finger cannot hover the heading, so its words sit beside it in
        // a target a tap opens.
        Some(words) if components::pointer::shows_help() => row()
            .items_center()
            .gap_by(Space::GROUP)
            .child(titled)
            .child(components::help_target(
                colors,
                format!("deck-options-section-{label}-help"),
                words,
            )),
        _ => titled,
    }
}
