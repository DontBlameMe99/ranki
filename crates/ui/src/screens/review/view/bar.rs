use crate::components::Tip;
use crate::keymap;
use ranki_model::CardType;
use ranki_motion::{animations, land};
use rune::{Cursor, El, Tx, col, el, row, text};

use crate::{
    app::{Action, State as AppState, UiAction, dispatch},
    components, icons, pointer,
    theme::{self, Bordered, Edge, Rounding},
};

use super::{balanced_progress_width, deck_name};
use crate::review::progress::{progress_fraction, queue_counts};
use crate::theme::Pad;
use crate::theme::Space;

#[derive(Clone, Copy)]
enum QueueKind {
    New,
    Learning,
    Review,
}

impl QueueKind {
    const fn index(self) -> u8 {
        match self {
            Self::New => 0,
            Self::Learning => 1,
            Self::Review => 2,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Learning => "Learning",
            Self::Review => "Review",
        }
    }

    const fn help(self) -> Option<&'static str> {
        match self {
            Self::New => None,
            Self::Learning => Some(
                "Cards still in their learning steps, back within minutes.",
            ),
            Self::Review => Some(
                "Cards that finished learning, due again in days or months.",
            ),
        }
    }

    fn is_active(self, active: Option<CardType>) -> bool {
        match self {
            Self::New => active == Some(CardType::New),
            Self::Learning => {
                matches!(
                    active,
                    Some(CardType::Learning | CardType::Relearning)
                )
            }
            Self::Review => active == Some(CardType::Review),
        }
    }
}

struct QueueBar {
    colors: theme::Palette,
    theme_kind: theme::Theme,
    counts: ranki_model::DeckStats,
    active: Option<CardType>,
}

impl QueueBar {
    fn counter(&self, kind: QueueKind) -> El {
        let index = kind.index();
        let hue = theme::queue_color(index, self.theme_kind);
        let ink = theme::queue_text(index, self.theme_kind);
        let active = kind.is_active(self.active);
        let value = match kind {
            QueueKind::New => self.counts.new_cards,
            QueueKind::Learning => self.counts.learning_cards,
            QueueKind::Review => self.counts.review_cards,
        };
        let mut counter = col()
            .items_center()
            .gap_by(Space::INLINE)
            .pad_b(Space::INLINE);
        if let Some(words) = kind.help() {
            counter = counter.tip(words);
        }
        counter
            .rim_on(
                Edge::Bottom,
                if active { hue } else { theme::alpha(hue, 0.0) },
            )
            .child(
                text(value.to_string())
                    .font(theme::text_style(
                        if active { 27.0 } else { 11.0 },
                        700.0,
                    ))
                    .color(ink),
            )
            .child(
                text(kind.name())
                    .font(theme::text_style(13.0, 400.0))
                    .color(self.colors.subtext),
            )
    }
}

fn queue_counters(state: &AppState) -> El {
    let colors = state.colors();
    let theme_kind = state.theme();
    let review = &state.review;
    let counts =
        queue_counts(review.current.as_ref(), &review.queue, &review.pending);
    let active = review.current.as_ref().map(|card| card.card_type);
    let bar = QueueBar {
        colors,
        theme_kind,
        counts,
        active,
    };
    row()
        .w_full()
        .justify_end()
        .items_end()
        .gap_by(Space::SECTION)
        .child(bar.counter(QueueKind::New))
        .child(bar.counter(QueueKind::Learning))
        .child(bar.counter(QueueKind::Review))
}

fn progress_header(state: &AppState, progress_width: f32) -> El {
    let colors = state.colors();
    col()
        .items_center()
        .gap_by(Space::INLINE)
        .child(
            text(deck_name(state))
                .font(theme::text_style(14.0, 600.0))
                .color(colors.text)
                .max_w(progress_width)
                .truncate()
                .help_when_truncated(deck_name(state)),
        )
        .child(
            el().key("review-progress")
                .w(progress_width)
                .h(theme::PROGRESS_HEIGHT)
                .rounded(Rounding::Pill)
                .fill(colors.surface0)
                .clipped(Rounding::Pill)
                .tip("How much of this session's queue you have answered.")
                .child(
                    el().key("review-progress-fill")
                        .w(progress_width * progress_fraction(state))
                        .h_full()
                        .rounded(Rounding::Pill)
                        .fill(colors.mauve)
                        .motion(land(animations().settle, state.animations())),
                ),
        )
}

pub(super) fn topbar(state: &AppState, width: f32) -> El {
    let colors = state.colors();
    let spring = land(animations().settle, state.animations());
    let topbar_compact = width < theme::NAV_AUTO_COMPACT_WIDTH;
    let progress_width = balanced_progress_width(width);
    let mut end_button = pointer::land_press(
        pointer::watch::<AppState>(row())
            .key("review-end")
            .role("button")
            .label("End session")
            .h(theme::BUTTON_HEIGHT)
            .min_w(theme::MOBILE_TOUCH_TARGET)
            .pad_x(Space::RELATED)
            .gap_by(Space::GROUP)
            .items_center()
            .rounded(Rounding::Control)
            .fill(colors.surface0)
            .rim(theme::alpha(colors.text, 0.0))
            .hover_fill(colors.surface1)
            .press_fill(pointer::press_fill(
                colors.surface1,
                theme::alpha(colors.text, 0.08),
            ))
            .focus_ring(2.0, 2.0, colors.mauve)
            .cursor(Cursor::Pointer)
            .motion(spring)
            .child(components::icon(&icons::ARROW_LEFT, 18.0, colors.text))
            .children((!topbar_compact).then(|| {
                text("End session")
                    .font(theme::text_style(14.0, 600.0))
                    .color(colors.text)
            }))
            .children({
                let hint = keymap::hint(state, Action::EndSession);
                (!topbar_compact && !hint.is_empty())
                    .then(|| components::keycap(colors, false, hint))
            })
            .on_press_tx(|app: &mut AppState, tx: &mut Tx| {
                dispatch(app, &UiAction::EndSession, tx);
            }),
    );

    if topbar_compact {
        end_button = end_button.tip("End session");
    }
    row()
        .h(theme::TOPBAR_HEIGHT)
        .w_full()
        .pad_x(theme::PAGE_X)
        .items_center()
        .child(col().grow(1.0).min_w(0.0).child(end_button.w_fit()))
        .child(progress_header(state, progress_width))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .children((!topbar_compact).then(|| queue_counters(state))),
        )
}
