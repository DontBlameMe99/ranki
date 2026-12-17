use rune::{El, TextStyle, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components::{self, BuildButton as _, Tone},
    icons,
    theme::{self, Style},
};

use super::State;
use super::chart;
use super::save::save;
use crate::theme::Pad;
use crate::theme::Space;

pub(super) struct DeckOptionsView<'a> {
    pub(super) ui: &'a State,
    pub(super) kit: &'a kit::Kit,
    pub(super) colors: theme::Palette,
    pub(super) width: f32,
}

impl DeckOptionsView<'_> {
    pub(super) fn build(&self) -> El {
        col()
            .key("deck-options-scroll")
            .w_full()
            .min_h(0.0)
            .gap_by(Space::RELATED)
            .child(self.section("Daily limits", None))
            .child(self.daily_fields())
            .child(self.section(
                "Learning steps",
                Some("How long a card waits between answers while you are still learning it."),
            ))
            .child(self.learning_fields())
            .child(self.section(
                "FSRS",
                Some("Free Spaced Repetition Scheduler, which picks each card's next interval."),
            ))
            .child(self.fsrs_fields())
    }

    fn daily_fields(&self) -> El {
        let kit = self.kit;
        let ui = self.ui;
        col()
            .gap_by(Space::RELATED)
            .child(
                components::LabelledField::new(
                    kit,
                    "New cards/day",
                    &ui.new_per_day,
                )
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
                .help(
                    "The most review cards this deck shows in a day. The rest \
                     wait for tomorrow.",
                )
                .placeholder("200")
                .on_edit(|app: &mut AppState| {
                    &mut app.deck_options.reviews_per_day
                })
                .build(),
            )
    }

    fn learning_fields(&self) -> El {
        let kit = self.kit;
        let ui = self.ui;
        col()
            .gap_by(Space::RELATED)
            .child(
                components::LabelledField::new(
                    kit,
                    "Learning steps",
                    &ui.learning_steps,
                )
                .help(
                    "Waits for a new card, as in 1m 10m. The last step \
                     graduates the card.",
                )
                .placeholder("1m 10m")
                .on_edit(|app: &mut AppState| {
                    &mut app.deck_options.learning_steps
                })
                .build(),
            )
            .child(
                components::LabelledField::new(
                    kit,
                    "Relearning steps",
                    &ui.relearning_steps,
                )
                .help("Waits for a forgotten card. 10m brings it back ten minutes later.")
                .placeholder("10m")
                .on_edit(|app: &mut AppState| {
                    &mut app.deck_options.relearning_steps
                })
                .build(),
            )
    }

    fn fsrs_fields(&self) -> El {
        let kit = self.kit;
        let ui = self.ui;
        col()
            .gap_by(Space::RELATED)
            .child(
                components::LabelledField::new(
                    kit,
                    "Desired retention",
                    &ui.desired_retention,
                )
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
            .child(chart::estimate(ui, self.colors, self.width))
    }

    fn section(&self, label: &'static str, help: Option<&'static str>) -> El {
        let title = text(label)
            .font(TextStyle::new(13.0, 700.0))
            .color(self.colors.mauve);
        match help {
            Some(words) => title.help(words),
            None => title,
        }
    }
}

pub(super) fn footer(style: Style) -> El {
    let save = components::Button::new(style, Tone::Primary, &icons::SAVE)
        .key("deck-options-save")
        .app("Save")
        .on_press_tx(|app: &mut AppState, _tx: &mut Tx| save(app));
    row()
        .w_full()
        .flex_wrap()
        .justify_end()
        .gap_by(Space::RELATED)
        .child(save)
}
