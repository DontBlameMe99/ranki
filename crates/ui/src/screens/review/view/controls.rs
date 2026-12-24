use crate::keymap;
use ranki_model::Rating;
use ranki_motion::{animations, land};
use rune::{Color, Cursor, El, Icon, Tx, col, row, text};

use crate::{
    app::{Action, State as AppState, UiAction, dispatch, display_key},
    components::{self, Tip},
    icons, pointer,
    review::progress::rating_name,
    theme::{self, Bordered, Rounding, Style},
};

use super::COMPACT_RATING_CELL_HEIGHT;
use crate::theme::Pad;
use crate::theme::Space;

const FULL_FOOTER_WIDTH: f32 = 600.0;

pub(super) fn reveal_button(state: &AppState, card_width: f32) -> El {
    let style = Style::new(state.colors(), state.theme());
    let spring = land(animations().settle, state.animations());
    components::pressable(
        components::shades(components::Tone::Primary, style),
        row()
            .key("review-reveal")
            .role("button")
            .label("Show answer")
            .w(card_width)
            .h(theme::CONTROL_HEIGHT)
            .items_center()
            .justify_center()
            .gap_by(Space::RELATED)
            .rounded(Rounding::Panel)
            .fill(style.colors.mauve)
            .color(style.ink())
            .motion(spring)
            .child(
                text("Show answer")
                    .font(theme::text_style(17.0, 600.0))
                    .color(style.ink()),
            )
            .children({
                let hint = keymap::hint(state, Action::ShowAnswer);
                (!theme::is_mobile_width(state.width) && !hint.is_empty()).then(
                    || {
                        components::button_keycap(
                            style.colors,
                            components::Tone::Primary,
                            hint,
                        )
                    },
                )
            })
            .on_press_tx(|app: &mut AppState, tx: &mut Tx| {
                dispatch(app, &UiAction::Reveal, tx);
            }),
    )
}

fn grade_children(name: &'static str, ink: Color, keycap: Option<El>) -> El {
    row()
        .items_center()
        .gap_by(Space::GROUP)
        .child(text(name).font(theme::text_style(16.0, 600.0)).color(ink))
        .children(keycap)
}

pub(super) fn rating_row(
    state: &AppState,
    style: Style,
    card_width: f32,
) -> El {
    let colors = style.colors;
    let compact = super::compact_review(state.width);
    let hints = !theme::is_mobile_width(state.width);
    let cell_height = if compact {
        COMPACT_RATING_CELL_HEIGHT
    } else {
        theme::CONTROL_HEIGHT
    };
    let grid_height = if compact {
        2.0 * COMPACT_RATING_CELL_HEIGHT + theme::RATING_GAP.px()
    } else {
        theme::CONTROL_HEIGHT
    };
    let cell_width = (card_width - theme::RATING_GAP.px()).max(0.0) / 2.0;
    let ratings = [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy];
    let mut row_el =
        row().w(card_width).h(grid_height).gap_by(theme::RATING_GAP);
    if compact {
        row_el = row_el.flex_wrap();
    }
    for (index, rating) in ratings.into_iter().enumerate() {
        let code = rating.code();
        let hue = theme::rating_fill(code, style.theme);
        let label = theme::rating_label(code, style.theme);
        let interval = state.review.previews.get(index).copied().unwrap_or(0);
        let shades = components::Shades {
            border: theme::alpha(hue, 0.4),
            fill: theme::alpha(hue, 0.14),
            ink: label,
            hover: theme::alpha(hue, 0.22),
            press: theme::alpha(hue, 0.3),
            focus: hue,
        };
        let mut cell = components::pressable(
            shades,
            col()
                .key(format!("review-rating-{code}"))
                .role("button")
                .label(rating_name(rating))
                .tip(next_interval_help(interval))
                .h(cell_height)
                .items_center()
                .justify_center()
                .gap_by(Space::INLINE)
                .rounded(Rounding::Panel)
                .fill(shades.fill)
                .motion(land(animations().settle, state.animations()))
                .child(
                    text(theme::preview_label(interval))
                        .font(theme::text_style(12.0, 400.0))
                        .color(colors.text),
                )
                .child(grade_children(
                    rating_name(rating),
                    label,
                    hints
                        .then(|| {
                            display_key(keymap::key(
                                &state.options.shortcuts,
                                Action::for_rating(rating),
                            ))
                        })
                        .filter(|cap| !cap.is_empty())
                        .map(|cap| components::keycap_tinted(hue, cap)),
                ))
                .on_press_tx(move |app: &mut AppState, tx: &mut Tx| {
                    dispatch(app, &UiAction::Grade(rating), tx);
                }),
        );
        cell = if compact {
            cell.w(cell_width)
        } else {
            cell.grow(1.0)
        };
        row_el = row_el.child(cell);
    }
    row_el
}

fn next_interval_help(interval: i32) -> String {
    if interval == 0 {
        String::from(
            "Ends learning for this card. It leaves the session queue.",
        )
    } else {
        format!("Comes back in {}.", theme::preview_label(interval))
    }
}

struct FooterAction<F> {
    style: Style,
    spring: rune::Spring,
    id: &'static str,
    label: &'static str,
    key: Option<String>,
    icon: Option<&'static Icon>,
    enabled: bool,
    height: f32,
    on_press: F,
}

impl<F> FooterAction<F>
where
    F: Fn(&mut AppState, &mut Tx) + 'static,
{
    fn build(self) -> El {
        let style = self.style;
        let spring = self.spring;
        let id = self.id;
        let label = self.label;
        let key = self.key;
        let icon = self.icon;
        let enabled = self.enabled;
        let height = self.height;
        let on_press = self.on_press;
        let ink = if enabled {
            style.colors.subtext
        } else {
            theme::alpha(style.colors.subtext, 0.4)
        };
        let tight = key.is_none();
        let gap = if tight {
            Space::INLINE.px()
        } else {
            Space::GROUP.px()
        };
        let padding = if tight {
            Space::INLINE.px()
        } else {
            Space::RELATED.px()
        };
        let mut button = pointer::watch::<AppState>(row())
            .key(format!("footer-{id}"))
            .role("button")
            .label(label)
            .h(height)
            .pad_x(Space::nearest(padding))
            .gap_by(Space::nearest(gap))
            .items_center()
            .rounded(Rounding::Control)
            .font(theme::text_style(13.0, 400.0))
            .color(ink)
            .children(icon.map(|glyph| components::icon(glyph, 16.0, ink)))
            .child(text(label).color(ink))
            .children(
                key.filter(|badge| enabled && !badge.is_empty())
                    .map(|badge| {
                        components::keycap(style.colors, false, badge)
                    }),
            );
        if enabled {
            button = pointer::land_press(
                button
                    .hover_fill(style.colors.surface1)
                    .press_fill(pointer::press_fill(
                        style.colors.surface1,
                        theme::alpha(style.colors.surface1, 0.75),
                    ))
                    .focus_ring(2.0, 2.0, style.colors.mauve)
                    .cursor(Cursor::Pointer)
                    .motion(spring)
                    .on_press_tx(on_press),
            );
        }
        button
    }
}

pub(super) fn footer(state: &AppState) -> El {
    let style = Style::new(state.colors(), state.theme());
    let spring = land(animations().settle, state.animations());
    let full = state.width >= FULL_FOOTER_WIDTH;
    let keys = full && !theme::is_mobile_width(state.width);
    let height = if theme::is_mobile_width(state.width) {
        theme::BUTTON_HEIGHT
    } else {
        theme::COMPACT_BUTTON_HEIGHT
    };
    let (edit, add) = if full {
        ("Edit card", "Add card")
    } else {
        ("Edit", "Add")
    };
    let hint = |action: Action| {
        keys.then(|| keymap::hint(state, action))
            .filter(|key| !key.is_empty())
    };
    row()
        .h(theme::FOOTER_HEIGHT)
        .w_full()
        .pad_x(theme::PAGE_X)
        .items_center()
        .justify_between()
        .child(row().gap_by(Space::INLINE).children(vec![
            FooterAction {
                style,
                spring,
                id: "Undo",
                label: "Undo",
                key: hint(Action::Undo),
                icon: Some(&icons::UNDO),
                enabled: !state.review.undo.is_empty(),
                height,
                on_press: |app: &mut AppState, tx: &mut Tx| {
                    dispatch(app, &UiAction::Undo, tx);
                },
            }.build(),
            FooterAction {
                style,
                spring,
                id: "Shortcuts",
                label: "Shortcuts",
                key: hint(Action::Shortcuts),
                icon: None,
                enabled: true,
                height,
                on_press: |app: &mut AppState, _tx: &mut Tx| {
                    app.set_help_open(true);
                },
            }.build(),
        ]))
        .child(row().gap_by(Space::INLINE).children(vec![
            FooterAction {
                style,
                spring,
                id: "Edit",
                label: edit,
                key: hint(Action::EditCard),
                icon: Some(&icons::PENCIL),
                enabled: state.review.current.is_some(),
                height,
                on_press: |app: &mut AppState, tx: &mut Tx| {
                    dispatch(app, &UiAction::EditCard, tx);
                },
            }.build(),
            FooterAction {
                style,
                spring,
                id: "Add",
                label: add,
                key: hint(Action::AddCard),
                icon: Some(&icons::PLUS),
                enabled: true,
                height,
                on_press: |app: &mut AppState, tx: &mut Tx| {
                    dispatch(app, &UiAction::OpenAdd, tx);
                },
            }.build(),
        ]))
}
