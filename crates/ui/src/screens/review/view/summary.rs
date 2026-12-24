use crate::components::Tip;
use crate::keymap;
use ranki_motion::land_whole;
use rune::{El, Tx, col, row, text};

use crate::{
    app::{Action, State as AppState, UiAction, dispatch},
    components::{self},
    icons,
    review::progress::{duration_label, session_elapsed, skipped_copy},
    theme::{self, Bordered, Rounding, Style},
};

use super::overline;
use crate::theme::Pad;
use crate::theme::Space;

struct SummaryUi<'a> {
    state: &'a AppState,
    style: Style,
    colors: theme::Palette,
    hints: bool,
    card_width: f32,
}

impl<'a> SummaryUi<'a> {
    const fn new(state: &'a AppState, style: Style, card_width: f32) -> Self {
        Self {
            state,
            style,
            colors: style.colors,
            hints: !theme::is_mobile_width(state.width),
            card_width,
        }
    }

    fn hint(&self, action: Action) -> Option<String> {
        self.hints
            .then(|| keymap::hint(self.state, action))
            .filter(|key| !key.is_empty())
    }

    fn button(&self, spec: SummaryButton) -> El {
        components::Button::new(self.style, spec.tone, spec.glyph)
            .build::<AppState>(spec.label)
            .key(format!("summary-{}", spec.label))
            .children(self.hint(spec.hint_action).map(|cap| {
                components::button_keycap(self.colors, spec.tone, cap)
            }))
            .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                dispatch(state, &spec.action, tx);
            })
    }

    fn tile(&self, spec: SummaryTile<'_>) -> El {
        col()
            .gap_by(Space::INLINE)
            .w(160.0)
            .pad(Space::RELATED)
            .rounded(Rounding::Panel)
            .rim(self.colors.surface1)
            .fill(self.colors.mantle)
            .child(overline(spec.label, self.colors.subtext))
            .child(
                text(spec.value)
                    .font(theme::text_style(22.0, 700.0))
                    .color(spec.hue),
            )
    }

    fn centered(&self, children: Vec<El>, key: &'static str) -> El {
        land_whole(
            col()
                .key(key)
                .grow(1.0)
                .w_full()
                .items_center()
                .justify_center()
                .child(
                    col()
                        .w(self.card_width)
                        .items_center()
                        .justify_center()
                        .gap_by(Space::BLOCK)
                        .pad(theme::STAGE_PADDING)
                        .rounded(Rounding::Stage)
                        .fill(self.colors.surface0)
                        .children(children),
                ),
        )
    }

    fn tiles(&self) -> El {
        let review = &self.state.review;
        row()
            .flex_wrap()
            .justify_center()
            .gap_by(Space::BLOCK)
            .child(self.tile(SummaryTile {
                label: "REVIEWED",
                value: &review.answered.to_string(),
                hue: self.colors.mauve,
            }))
            .child(self.tile(SummaryTile {
                label: "AGAIN",
                value: &review.again_count.to_string(),
                hue: self.colors.red,
            }))
            .child(self.tile(SummaryTile {
                label: "TIME",
                value: &duration_label(session_elapsed(self.state)),
                hue: self.colors.green,
            }))
    }
}

struct SummaryButton {
    tone: components::Tone,
    glyph: &'static rune::Icon,
    label: &'static str,
    hint_action: Action,
    action: UiAction,
}

#[derive(Clone, Copy)]
struct SummaryTile<'a> {
    label: &'a str,
    value: &'a str,
    hue: rune::Color,
}

pub(super) fn summary_view(
    state: &AppState,
    style: Style,
    card_width: f32,
) -> El {
    let ui = SummaryUi::new(state, style, card_width);
    let colors = ui.colors;
    let review = &state.review;
    let mut children = vec![
        text("Studying complete")
            .font(theme::text_style(32.0, 700.0))
            .color(colors.text),
        ui.tiles(),
    ];
    if review.load_errors > 0 {
        children.push(
            text(skipped_copy(review.load_errors))
                .font(theme::text_style(14.0, 400.0))
                .color(colors.subtext),
        );
    }
    if review.more_due() {
        children.push(
            text("More cards are due now.")
                .font(theme::text_style(14.0, 400.0))
                .color(colors.subtext),
        );
    }
    let mut buttons = vec![ui.button(SummaryButton {
        tone: components::Tone::Outline,
        glyph: &icons::ARROW_LEFT,
        label: "Back to decks",
        hint_action: Action::EndSession,
        action: UiAction::EndSession,
    })];
    if review.more_due() {
        buttons.push(ui.button(SummaryButton {
            tone: components::Tone::Primary,
            glyph: &icons::PLAY,
            label: "Study again",
            hint_action: Action::StudyAgain,
            action: UiAction::StudyAgain,
        }));
    }
    children.push(row().gap_by(Space::GROUP).children(buttons));
    ui.centered(children, "review-summary")
}

pub(super) fn caught_up_view(
    state: &AppState,
    style: Style,
    card_width: f32,
) -> El {
    let ui = SummaryUi::new(state, style, card_width);
    let offered = state.review.study_ahead.is_some();
    let (offer_tone, exit_tone) = if offered {
        (components::Tone::Primary, components::Tone::Neutral)
    } else {
        (components::Tone::Neutral, components::Tone::Primary)
    };
    let mut buttons = col().items_center().gap_by(Space::RELATED);
    if offered {
        buttons = buttons.child(
            components::Button::new(ui.style, offer_tone, &icons::PLAY)
                .key("caught-up-study-ahead")
                .build::<AppState>("Study ahead")
                .margin_t(Space::GROUP)
                .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                    dispatch(state, &UiAction::StudyAhead, tx);
                })
                .tip("Study cards before they are due, ahead of schedule."),
        );
    }
    buttons = buttons.child(ui.button(SummaryButton {
        tone: exit_tone,
        glyph: &icons::ARROW_LEFT,
        label: "Back to decks",
        hint_action: Action::EndSession,
        action: UiAction::EndSession,
    }));
    ui.centered(
        vec![
            text("All caught up")
                .font(theme::text_style(32.0, 700.0))
                .color(ui.colors.text),
            buttons,
        ],
        "review-caught-up",
    )
}

pub(super) fn load_failure_view(state: &AppState, message: &str) -> El {
    let style = Style::new(state.colors(), state.theme());
    let ui = SummaryUi::new(state, style, theme::stage_width(state.width));
    ui.centered(
        vec![
            text("Could not load cards")
                .font(theme::text_style(28.0, 700.0))
                .color(ui.colors.text),
            text(message)
                .font(theme::text_style(14.0, 400.0))
                .color(ui.colors.subtext),
            row().gap_by(Space::GROUP).children(vec![
                ui.button(SummaryButton {
                    tone: components::Tone::Outline,
                    glyph: &icons::ARROW_LEFT,
                    label: "Back to decks",
                    hint_action: Action::EndSession,
                    action: UiAction::EndSession,
                }),
                ui.button(SummaryButton {
                    tone: components::Tone::Primary,
                    glyph: &icons::REFRESH_CW,
                    label: "Try again",
                    hint_action: Action::StudyAgain,
                    action: UiAction::StudyAgain,
                }),
            ]),
        ],
        "review-load-failure",
    )
}
