//! Review bar, footer, rating controls, and session summaries.

use ranki_model::{CardType, Rating};
use rune::{Cursor, Cx, El, Icon, TextStyle, Tx, col, el, row, text};

use crate::{
    app::{State as AppState, UiAction, dispatch, display_answer_key},
    components, icons,
    theme::{self, Style},
};

use super::super::{
    duration_label, progress_fraction, queue_counts, rating_name,
    session_elapsed, skipped_copy, summary_title,
};
use super::{
    COMPACT_RATING_CELL_HEIGHT, balanced_progress_width, compact_review,
    deck_name,
};

fn keycap(
    colors: theme::Palette,
    on_accent: bool,
    label: impl Into<String>,
) -> El {
    components::keycap(colors, on_accent, label)
}

pub(super) fn overline(label: &str, color: rune::Color) -> El {
    text(label)
        .font(TextStyle::new(11.0, 700.0).tracking(1.0))
        .color(color)
}

pub(super) fn separator(colors: theme::Palette) -> El {
    row()
        .w_full()
        .items_center()
        .gap(theme::SPACE_RELATED)
        .child(el().h(1.0).grow(1.0).fill(colors.surface1))
        .child(overline("ANSWER", colors.subtext))
        .child(el().h(1.0).grow(1.0).fill(colors.surface1))
}

#[expect(
    clippy::too_many_arguments,
    reason = "a counter is one declarative widget"
)]
fn queue_counter(
    colors: theme::Palette,
    name: &'static str,
    value: usize,
    ink: rune::Color,
    hue: rune::Color,
    active: bool,
) -> El {
    col()
        .items_center()
        .gap(theme::SPACE_INLINE)
        .pb(theme::SPACE_INLINE)
        .border_sides(
            [0.0, 0.0, 2.0, 0.0],
            if active { hue } else { theme::alpha(hue, 0.0) },
        )
        .child(
            text(value.to_string())
                .font(TextStyle::new(if active { 27.0 } else { 11.0 }, 700.0))
                .color(ink),
        )
        .child(
            text(name)
                .font(TextStyle::new(13.0, 400.0))
                .color(colors.subtext),
        )
}

#[expect(
    clippy::needless_pass_by_ref_mut,
    clippy::too_many_lines,
    reason = "the top bar is one layout sequence"
)]
pub(super) fn topbar(
    state: &AppState,
    cx: &mut Cx<AppState>,
    width: f32,
) -> El {
    let colors = state.colors();
    let theme_kind = state.theme();
    let review = &state.review;
    let topbar_compact = width < theme::NAV_AUTO_COMPACT_WIDTH;
    let progress_width = balanced_progress_width(width);
    let fraction = progress_fraction(state);
    let spring = theme::motion(
        state
            .options
            .reduce_motion
            .unwrap_or_else(|| cx.is_reduced_motion()),
    );
    let counts =
        queue_counts(review.current.as_ref(), &review.queue, &review.pending);
    let active = review.current.as_ref().map(|card| card.card_type);
    let counters = row()
        .w_full()
        .justify_end()
        .items_end()
        .gap(theme::SPACE_SECTION)
        .child(queue_counter(
            colors,
            "New",
            counts.new_cards,
            theme::queue_text(0, theme_kind),
            theme::queue_color(0, theme_kind),
            active == Some(CardType::New),
        ))
        .child(queue_counter(
            colors,
            "Learning",
            counts.learning_cards,
            theme::queue_text(1, theme_kind),
            theme::queue_color(1, theme_kind),
            matches!(active, Some(CardType::Learning | CardType::Relearning)),
        ))
        .child(queue_counter(
            colors,
            "Review",
            counts.review_cards,
            theme::queue_text(2, theme_kind),
            theme::queue_color(2, theme_kind),
            active == Some(CardType::Review),
        ));
    let end_button = row()
        .key("review-end")
        .role("button")
        .label("End session")
        .h(theme::BUTTON_HEIGHT)
        .px(theme::SPACE_RELATED)
        .gap(theme::SPACE_GROUP)
        .items_center()
        .radius(12.0)
        .fill(colors.surface0)
        .border(1.0, theme::alpha(colors.text, 0.0))
        .hover_fill(colors.surface1)
        .press_fill(theme::alpha(colors.text, 0.08))
        .focus_ring(2.0, 2.0, colors.mauve)
        .cursor(Cursor::Pointer)
        .motion(spring)
        .child(components::icon(&icons::ARROW_LEFT, 18.0, colors.text))
        .children((!topbar_compact).then(|| {
            text("End session")
                .font(TextStyle::new(14.0, 600.0))
                .color(colors.text)
        }))
        .children((!topbar_compact).then(|| keycap(colors, false, "Esc")))
        .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
            dispatch(state, UiAction::EndSession, tx);
        });
    let sized_end = if topbar_compact {
        end_button.w(120.0)
    } else {
        end_button.w_fit()
    };

    row()
        .h(theme::TOPBAR_HEIGHT)
        .w_full()
        .px(theme::PAGE_X)
        .items_center()
        .child(col().grow(1.0).min_w(0.0).child(sized_end))
        .child(
            col()
                .items_center()
                .gap(theme::SPACE_INLINE)
                .child(
                    text(deck_name(state))
                        .font(TextStyle::new(14.0, 600.0))
                        .color(colors.text)
                        .max_w(progress_width)
                        .truncate(),
                )
                .child(
                    el().key("review-progress")
                        .w(progress_width)
                        .h(theme::PROGRESS_HEIGHT)
                        .radius(3.0)
                        .fill(colors.surface0)
                        .clip_rounded(3.0)
                        .child(
                            el().key("review-progress-fill")
                                .w(progress_width * fraction)
                                .h_full()
                                .radius(3.0)
                                .fill(colors.mauve)
                                .motion(spring),
                        ),
                ),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .children((!topbar_compact).then_some(counters)),
        )
}

#[expect(
    clippy::too_many_arguments,
    reason = "a summary button carries its label, key, and action"
)]
fn summary_button(
    style: Style,
    tone: components::ButtonTone,
    label: &'static str,
    key: &'static str,
    action: UiAction,
) -> El {
    components::button(style, tone, label)
        .key(format!("summary-{label}"))
        .child(keycap(
            style.colors,
            tone == components::ButtonTone::Primary,
            key,
        ))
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
        .gap(theme::SPACE_INLINE)
        .w(160.0)
        .padding(theme::SPACE_RELATED)
        .radius(16.0)
        .border(1.0, colors.surface1)
        .fill(colors.mantle)
        .child(overline(label, colors.subtext))
        .child(text(value).font(TextStyle::new(22.0, 700.0)).color(hue))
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
                .gap(theme::SPACE_BLOCK)
                .padding(theme::SPACE_GUTTER)
                .radius(theme::STAGE_RADIUS)
                .fill(style.colors.surface0)
                .children(children),
        )
}

pub(super) fn summary_view(
    state: &AppState,
    style: Style,
    card_width: f32,
) -> El {
    let colors = style.colors;
    let review = &state.review;
    let mut children = vec![
        overline("SESSION COMPLETE", colors.subtext),
        text(summary_title(review.answered))
            .font(TextStyle::new(32.0, 700.0))
            .color(colors.text),
        row()
            .flex_wrap()
            .justify_center()
            .gap(theme::SPACE_BLOCK)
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
            )),
    ];
    if review.load_errors > 0 {
        children.push(
            text(skipped_copy(review.load_errors))
                .font(TextStyle::new(14.0, 400.0))
                .color(colors.subtext),
        );
    }
    if review.more_due {
        children.push(
            text("More cards are due now.")
                .font(TextStyle::new(14.0, 400.0))
                .color(colors.subtext),
        );
    }
    let mut buttons = vec![summary_button(
        style,
        components::ButtonTone::Neutral,
        "Back to decks",
        "Esc",
        UiAction::EndSession,
    )];
    if review.more_due {
        buttons.push(summary_button(
            style,
            components::ButtonTone::Primary,
            "Study again",
            "S",
            UiAction::StudyAgain,
        ));
    }
    children.push(row().gap(theme::SPACE_GROUP).children(buttons));
    centered_state(style, card_width, children, "review-summary")
}

pub(super) fn caught_up_view(style: Style, card_width: f32) -> El {
    centered_state(
        style,
        card_width,
        vec![
            text("All caught up")
                .font(TextStyle::new(32.0, 700.0))
                .color(style.colors.text),
            summary_button(
                style,
                components::ButtonTone::Primary,
                "Back to decks",
                "Esc",
                UiAction::EndSession,
            ),
        ],
        "review-caught-up",
    )
}

pub(super) fn load_failure_view(
    style: Style,
    card_width: f32,
    message: &str,
) -> El {
    centered_state(
        style,
        card_width,
        vec![
            text("Could not load cards")
                .font(TextStyle::new(28.0, 700.0))
                .color(style.colors.text),
            text(message)
                .font(TextStyle::new(14.0, 400.0))
                .color(style.colors.subtext),
            row().gap(theme::SPACE_GROUP).children(vec![
                summary_button(
                    style,
                    components::ButtonTone::Neutral,
                    "Back to decks",
                    "Esc",
                    UiAction::EndSession,
                ),
                summary_button(
                    style,
                    components::ButtonTone::Primary,
                    "Try again",
                    "S",
                    UiAction::StudyAgain,
                ),
            ]),
        ],
        "review-load-failure",
    )
}

pub(super) fn reveal_button(
    style: Style,
    card_width: f32,
    spring: rune::Spring,
) -> El {
    row()
        .key("review-reveal")
        .role("button")
        .label("Show answer")
        .w(card_width)
        .h(theme::CONTROL_HEIGHT)
        .items_center()
        .justify_center()
        .gap(theme::SPACE_RELATED)
        .radius(18.0)
        .fill(style.colors.mauve)
        .border(1.0, theme::alpha(style.colors.text, 0.0))
        .color(style.ink())
        .hover_fill(theme::accent_hover(style.theme))
        .press_fill(theme::accent_press(style.theme))
        .focus_ring(2.0, 2.0, style.ink())
        .cursor(Cursor::Pointer)
        .motion(spring)
        .child(
            text("Show answer")
                .font(TextStyle::new(17.0, 600.0))
                .color(style.ink()),
        )
        .child(keycap(style.colors, true, "Space"))
        .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
            dispatch(state, UiAction::Reveal, tx);
        })
}

fn rating_keycap(hue: rune::Color, label: String) -> El {
    row()
        .px(theme::SPACE_GROUP)
        .py(theme::SPACE_INLINE)
        .radius(6.0)
        .fill(theme::alpha(hue, 0.2))
        .child(text(label).font(TextStyle::new(11.0, 400.0)).color(hue))
}

#[expect(
    clippy::too_many_arguments,
    reason = "the rating row is one layout sequence"
)]
pub(super) fn rating_row(
    state: &AppState,
    style: Style,
    card_width: f32,
    compact: bool,
    spring: rune::Spring,
) -> El {
    let colors = style.colors;
    let cell_height = if compact {
        COMPACT_RATING_CELL_HEIGHT
    } else {
        theme::CONTROL_HEIGHT
    };
    let grid_height = if compact {
        2.0 * COMPACT_RATING_CELL_HEIGHT + theme::RATING_GAP
    } else {
        theme::CONTROL_HEIGHT
    };
    let cell_width = (card_width - theme::RATING_GAP).max(0.0) / 2.0;
    let ratings = [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy];
    let mut row_el = row().w(card_width).h(grid_height).gap(theme::RATING_GAP);
    if compact {
        row_el = row_el.flex_wrap();
    }
    for (index, rating) in ratings.into_iter().enumerate() {
        let code = rating.code();
        let hue = theme::rating_fill(code, style.theme);
        let label = theme::rating_label(code, style.theme);
        let interval = state.review.previews.get(index).copied().unwrap_or(0);
        let mut cell = col()
            .key(format!("review-rating-{code}"))
            .role("button")
            .label(rating_name(rating))
            .h(cell_height)
            .items_center()
            .justify_center()
            .gap(theme::SPACE_INLINE)
            .radius(18.0)
            .fill(theme::alpha(hue, 0.14))
            .border(1.0, theme::alpha(hue, 0.4))
            .hover_fill(theme::alpha(hue, 0.22))
            .press_fill(theme::alpha(hue, 0.3))
            .focus_ring(2.0, 2.0, hue)
            .cursor(Cursor::Pointer)
            .motion(spring)
            .child(
                text(theme::interval_label(interval))
                    .font(TextStyle::new(12.0, 400.0))
                    .color(colors.text),
            )
            .child(
                row()
                    .items_center()
                    .gap(theme::SPACE_GROUP)
                    .child(
                        text(rating_name(rating))
                            .font(TextStyle::new(16.0, 600.0))
                            .color(label),
                    )
                    .child(rating_keycap(
                        hue,
                        display_answer_key(
                            state.options.study.answer_key(rating),
                        ),
                    )),
            )
            .on_press_tx(move |app: &mut AppState, tx: &mut Tx| {
                dispatch(app, UiAction::Grade(rating), tx);
            });
        cell = if compact {
            cell.w(cell_width)
        } else {
            cell.grow(1.0)
        };
        row_el = row_el.child(cell);
    }
    row_el
}

#[expect(
    clippy::too_many_arguments,
    reason = "a footer action carries its label, hint, icon, and handler"
)]
fn footer_action<F>(
    style: Style,
    spring: rune::Spring,
    label: &'static str,
    key: Option<&'static str>,
    icon: Option<&'static Icon>,
    enabled: bool,
    on_press: F,
) -> El
where
    F: Fn(&mut AppState, &mut Tx) + 'static,
{
    let ink = if enabled {
        style.colors.subtext
    } else {
        theme::alpha(style.colors.subtext, 0.4)
    };
    let tight = key.is_none();
    let gap = if tight {
        theme::SPACE_INLINE
    } else {
        theme::SPACE_GROUP
    };
    let padding = if tight {
        theme::SPACE_INLINE
    } else {
        theme::SPACE_RELATED
    };
    let mut button = row()
        .key(format!("footer-{label}"))
        .role("button")
        .label(label)
        .h(36.0)
        .px(padding)
        .gap(gap)
        .items_center()
        .radius(10.0)
        .font(TextStyle::new(13.0, 400.0))
        .color(ink)
        .children(icon.map(|glyph| components::icon(glyph, 16.0, ink)))
        .child(text(label).color(ink))
        .children(
            key.filter(|_| enabled)
                .map(|badge| keycap(style.colors, false, badge)),
        );
    if enabled {
        button = button
            .hover_fill(style.colors.surface1)
            .press_fill(theme::alpha(style.colors.surface1, 0.75))
            .focus_ring(2.0, 2.0, style.colors.mauve)
            .cursor(Cursor::Pointer)
            .motion(spring)
            .on_press_tx(on_press);
    }
    button
}

pub(super) fn footer(state: &AppState, spring: rune::Spring) -> El {
    let style = Style::new(state.colors(), state.theme());
    let compact = compact_review(state.width);
    row()
        .h(theme::FOOTER_HEIGHT)
        .w_full()
        .px(theme::PAGE_X)
        .items_center()
        .justify_between()
        .child(row().gap(theme::SPACE_INLINE).children(vec![
            footer_action(
                style,
                spring,
                "Undo",
                (!compact).then_some("Ctrl Z"),
                Some(&icons::UNDO),
                state.review.last_grade.is_some(),
                |app: &mut AppState, tx: &mut Tx| {
                    dispatch(app, UiAction::Undo, tx);
                },
            ),
            footer_action(
                style,
                spring,
                "Shortcuts",
                (!compact).then_some("?"),
                None,
                true,
                |app: &mut AppState, _tx: &mut Tx| {
                    app.help_open = true;
                },
            ),
        ]))
        .child(row().gap(theme::SPACE_INLINE).child(footer_action(
            style,
            spring,
            "Add card",
            (!compact).then_some("A"),
            Some(&icons::PLUS),
            true,
            |app: &mut AppState, tx: &mut Tx| {
                dispatch(app, UiAction::OpenAdd, tx);
            },
        )))
}
