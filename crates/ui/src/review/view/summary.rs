//! Study summary panels: session complete, caught up, and load failure.

use crate::components::Tip;
use ranki_motion::land_whole;
use rune::{El, Tx, col, row, text};

use crate::{
    app::{Action, State as AppState, UiAction, dispatch, keymap},
    components, icons,
    review::progress::{duration_label, session_elapsed, skipped_copy},
    theme::{self, Bordered, Rounding, Style},
};

use super::overline;
use crate::theme::Pad;
use crate::theme::Space;

fn summary_hint(
    state: &AppState,
    hints: bool,
    action: Action,
) -> Option<String> {
    hints
        .then(|| keymap::hint(state, action))
        .filter(|key| !key.is_empty())
}

#[expect(
    clippy::too_many_arguments,
    reason = "a summary button carries its label, key, and action"
)]
fn summary_button(
    style: Style,
    tone: components::Tone,
    glyph: &'static rune::Icon,
    label: &'static str,
    key: Option<String>,
    action: UiAction,
) -> El {
    components::button(style, tone, glyph, label)
        .key(format!("summary-{label}"))
        .children(
            key.map(|cap| components::button_keycap(style.colors, tone, cap)),
        )
        .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
            dispatch(state, action.clone(), tx);
        })
}

#[expect(
    clippy::too_many_arguments,
    reason = "a summary tile carries its label, value, and hue"
)]
fn summary_tile(
    label: &str,
    value: &str,
    hue: rune::Color,
    colors: theme::Palette,
) -> El {
    col()
        .gap_by(Space::INLINE)
        .w(160.0)
        .pad(Space::RELATED)
        .rounded(Rounding::Panel)
        .rim(colors.surface1)
        .fill(colors.mantle)
        .child(overline(label, colors.subtext))
        .child(text(value).font(theme::text_style(22.0, 700.0)).color(hue))
}

#[expect(
    clippy::too_many_arguments,
    reason = "state views share one centered panel"
)]
fn centered_state(
    style: Style,
    card_width: f32,
    children: Vec<El>,
    key: &'static str,
) -> El {
    land_whole(
        col()
            .key(key)
            .grow(1.0)
            .w_full()
            .items_center()
            .justify_center()
            .child(
                col()
                    .w(card_width)
                    .items_center()
                    .justify_center()
                    .gap_by(Space::BLOCK)
                    .pad(theme::STAGE_PADDING)
                    .rounded(Rounding::Stage)
                    .fill(style.colors.surface0)
                    .children(children),
            ),
    )
}

/// The tiles and counts shown once the session has nothing left to grade.
fn summary_tiles(state: &AppState, colors: theme::Palette) -> El {
    let review = &state.review;
    row()
        .flex_wrap()
        .justify_center()
        .gap_by(Space::BLOCK)
        .child(summary_tile(
            "REVIEWED",
            &review.answered.to_string(),
            colors.mauve,
            colors,
        ))
        .child(summary_tile(
            "AGAIN",
            &review.again_count.to_string(),
            colors.red,
            colors,
        ))
        .child(summary_tile(
            "TIME",
            &duration_label(session_elapsed(state)),
            colors.green,
            colors,
        ))
}

pub(super) fn summary_view(
    state: &AppState,
    style: Style,
    card_width: f32,
) -> El {
    let colors = style.colors;
    let hints = !theme::is_mobile_width(state.width);
    let review = &state.review;
    let mut children = vec![
        text("Studying complete")
            .font(theme::text_style(32.0, 700.0))
            .color(colors.text),
        summary_tiles(state, colors),
    ];
    if review.load_errors > 0 {
        children.push(
            text(skipped_copy(review.load_errors))
                .font(theme::text_style(14.0, 400.0))
                .color(colors.subtext),
        );
    }
    if review.more_due {
        children.push(
            text("More cards are due now.")
                .font(theme::text_style(14.0, 400.0))
                .color(colors.subtext),
        );
    }
    let mut buttons = vec![summary_button(
        style,
        components::Tone::Outline,
        &icons::ARROW_LEFT,
        "Back to decks",
        summary_hint(state, hints, Action::EndSession),
        UiAction::EndSession,
    )];
    if review.more_due {
        buttons.push(summary_button(
            style,
            components::Tone::Primary,
            &icons::PLAY,
            "Study again",
            summary_hint(state, hints, Action::StudyAgain),
            UiAction::StudyAgain,
        ));
    }
    children.push(row().gap_by(Space::GROUP).children(buttons));
    centered_state(style, card_width, children, "review-summary")
}

/// The caught-up panel, with the study ahead offer when the deck has cards
/// coming.
pub(super) fn caught_up_view(
    state: &AppState,
    style: Style,
    card_width: f32,
) -> El {
    let hints = !theme::is_mobile_width(state.width);
    let offered = state.review.study_ahead.is_some();
    // The panel paints `surface0`, so a neutral button has no fill of its own
    // and only a `surface1` rim, under 1.5:1, marks it. One button keeps the
    // accent fill, which clears 3:1 at rest against this surface.
    let (offer_tone, exit_tone) = if offered {
        (components::Tone::Primary, components::Tone::Neutral)
    } else {
        (components::Tone::Neutral, components::Tone::Primary)
    };
    let mut buttons = col().items_center().gap_by(Space::RELATED);
    if offered {
        buttons = buttons.child(
            components::dialog_button(
                style,
                offer_tone,
                &icons::PLAY,
                "caught-up-study-ahead",
                "Study ahead",
                None,
            )
            .margin_t(Space::GROUP)
            .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                dispatch(state, UiAction::StudyAhead, tx);
            })
            .tip("Study cards before they are due, ahead of schedule."),
        );
    }
    buttons = buttons.child(summary_button(
        style,
        exit_tone,
        &icons::ARROW_LEFT,
        "Back to decks",
        summary_hint(state, hints, Action::EndSession),
        UiAction::EndSession,
    ));
    centered_state(
        style,
        card_width,
        vec![
            text("All caught up")
                .font(theme::text_style(32.0, 700.0))
                .color(style.colors.text),
            buttons,
        ],
        "review-caught-up",
    )
}

pub(super) fn load_failure_view(state: &AppState, message: &str) -> El {
    let style = Style::new(state.colors(), state.theme());
    let card_width = theme::stage_width(state.width);
    let hints = !theme::is_mobile_width(state.width);
    centered_state(
        style,
        card_width,
        vec![
            text("Could not load cards")
                .font(theme::text_style(28.0, 700.0))
                .color(style.colors.text),
            text(message)
                .font(theme::text_style(14.0, 400.0))
                .color(style.colors.subtext),
            row().gap_by(Space::GROUP).children(vec![
                summary_button(
                    style,
                    components::Tone::Outline,
                    &icons::ARROW_LEFT,
                    "Back to decks",
                    summary_hint(state, hints, Action::EndSession),
                    UiAction::EndSession,
                ),
                summary_button(
                    style,
                    components::Tone::Primary,
                    &icons::REFRESH_CW,
                    "Try again",
                    summary_hint(state, hints, Action::StudyAgain),
                    UiAction::StudyAgain,
                ),
            ]),
        ],
        "review-load-failure",
    )
}
