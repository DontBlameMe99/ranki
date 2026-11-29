//! Rows, columns, and panels drawn by the browse screen.

use ranki_model::Id;
use rune::{El, PointerPress, TextStyle, Tx, col, el, row, text};

use super::{
    data::{
        ACTION_WIDTH, BrowseGroup, BrowserRow, CARD_HEIGHT, DECK_COLUMN,
        DUE_COLUMN, GROUP_HEIGHT,
    },
    open_card_menu, select_card, toggle_group,
};
use crate::{
    app::{State as AppState, UiAction, dispatch},
    components::{self, ButtonTone},
    icons,
    theme::{self, Style},
};

pub(super) fn cell(
    label: impl Into<String>,
    column_width: Option<f32>,
    colors: theme::Palette,
) -> El {
    let label_el = text(label)
        .font(TextStyle::new(12.0, 600.0).tracking(0.3))
        .color(colors.subtext)
        .truncate();
    match column_width {
        Some(width) => label_el.w(width),
        None => label_el.grow(1.0).min_w(0.0),
    }
}

pub(super) fn group_row(group: &BrowseGroup, colors: theme::Palette) -> El {
    let path = group.path.clone();
    let glyph = if group.has_children {
        &icons::LAYERS
    } else {
        &icons::BOOK
    };
    let bg = theme::blend(colors.mantle, colors.surface0, 0.45);
    row()
        .key(format!("browse-group-{}", group.path))
        .h(GROUP_HEIGHT)
        .w_full()
        .px(theme::SPACE_BLOCK)
        .gap(theme::SPACE_GROUP)
        .items_center()
        .fill(bg)
        .hover_fill(theme::blend(bg, colors.surface1, 0.5))
        .press_fill(theme::blend(bg, colors.crust, 0.12))
        .focus_ring(2.0, 2.0, colors.mauve)
        .cursor(rune::Cursor::Pointer)
        .role("button")
        .label(format!("Toggle deck {}", group.path))
        .on_press_tx(move |state: &mut AppState, _tx| {
            toggle_group(state, &path);
        })
        .child(components::icon(
            if group.expanded {
                &icons::CHEVRON_DOWN
            } else {
                &icons::CHEVRON_RIGHT
            },
            18.0,
            colors.overlay,
        ))
        .child(components::icon_tile(colors.mauve, glyph))
        .child(
            text(&group.path)
                .font(TextStyle::new(14.0, 600.0))
                .color(colors.text)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            text(format!("{} cards", group.count))
                .font(TextStyle::new(12.0, 400.0))
                .color(colors.subtext),
        )
}

#[expect(
    clippy::too_many_arguments,
    reason = "the row needs its id, cached data, selection, and palette"
)]
pub(super) fn card_row(
    id: Id,
    row_data: &BrowserRow,
    active: bool,
    colors: theme::Palette,
) -> El {
    let front = row_data.preview.clone();
    let deck = row_data.deck.clone();
    let due = row_data.due.clone();
    let bg = if active {
        colors.surface0
    } else {
        colors.mantle
    };
    let mut line = row()
        .key(format!("browse-row-{id}"))
        .h(CARD_HEIGHT)
        .w_full()
        .px(theme::SPACE_BLOCK)
        .pl(theme::SPACE_BLOCK + theme::SPACE_SECTION + theme::SPACE_INLINE)
        .gap(theme::SPACE_INLINE)
        .items_center()
        .fill(bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface0)
        .hover_fill(theme::blend(colors.surface0, colors.surface1, 0.5))
        .press_fill(theme::blend(colors.surface0, colors.surface1, 0.7))
        .focus_ring(2.0, 2.0, colors.mauve)
        .cursor(rune::Cursor::Pointer)
        .role("button")
        .label(format!("Select card {front}"))
        .on_press_tx(move |state: &mut AppState, _tx| select_card(state, id))
        .on_secondary_press(move |state: &mut AppState, press, _tx| {
            open_card_menu(state, id, press);
        })
        .child(
            text(front)
                .font(TextStyle::new(13.0, 500.0))
                .color(colors.text)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(cell(deck, Some(DECK_COLUMN), colors))
        .child(cell(due, Some(DUE_COLUMN), colors))
        .child(
            row()
                .key(format!("browse-menu-{id}"))
                .w(ACTION_WIDTH)
                .h(30.0)
                .items_center()
                .justify_center()
                .radius(8.0)
                .hover_fill(theme::alpha(colors.mauve, 0.12))
                .press_fill(theme::alpha(colors.mauve, 0.22))
                .focus_ring(2.0, 2.0, colors.mauve)
                .cursor(rune::Cursor::Pointer)
                .role("button")
                .label("Card actions")
                .help("Click to manage card")
                .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                    let at = tx.press_point().map_or(
                        PointerPress {
                            x: state.width - 200.0,
                            y: 120.0,
                        },
                        |press| PointerPress {
                            x: press.window_x,
                            y: press.window_y,
                        },
                    );
                    open_card_menu(state, id, at);
                })
                .child(components::icon(&icons::MORE, 18.0, colors.overlay)),
        );
    if active {
        line = line.child(
            el().absolute(0.0, 0.0)
                .w(2.0)
                .h(CARD_HEIGHT)
                .fill(colors.mauve)
                .a11y_hidden(),
        );
    }
    line
}

pub(super) fn meta(
    label: impl Into<String>,
    value: &str,
    colors: theme::Palette,
) -> El {
    row()
        .w_full()
        .gap(theme::SPACE_RELATED)
        .child(
            row().w(96.0).shrink().min_w(0.0).child(
                text(label)
                    .font(TextStyle::new(12.0, 400.0))
                    .color(colors.subtext),
            ),
        )
        .child(
            row().grow(1.0).min_w(0.0).child(
                text(value.to_owned())
                    .font(TextStyle::new(12.0, 400.0))
                    .color(colors.text)
                    .truncate(),
            ),
        )
}

pub(super) fn empty_state(
    state: &AppState,
    style: Style,
    problem: Option<&str>,
) -> El {
    let colors = style.colors;
    let query = state.browse.search.text.trim();
    let (title, detail) = problem.map_or_else(
        || {
            if query.is_empty() {
                (
                    "No cards yet",
                    "Add a card to start browsing your collection",
                )
            } else {
                ("No cards match", "Try a different search")
            }
        },
        |message| ("Could not search", message),
    );
    let mut empty = col()
        .grow(1.0)
        .w_full()
        .items_center()
        .justify_center()
        .gap(theme::SPACE_RELATED)
        .py(theme::SPACE_GUTTER)
        .child(
            text(title)
                .font(TextStyle::new(18.0, 600.0))
                .color(colors.text),
        )
        .child(
            text(detail.to_owned())
                .font(TextStyle::new(13.0, 400.0))
                .color(colors.subtext),
        );
    if !query.is_empty() {
        empty = empty.child(
            components::button(style, ButtonTone::Neutral, "Clear search")
                .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                    dispatch(state, UiAction::ClearBrowseSearch, tx);
                }),
        );
    } else if problem.is_none() {
        empty = empty.child(
            components::button(style, ButtonTone::Primary, "Add card")
                .key("browse-empty-add")
                .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                    dispatch(state, UiAction::OpenAdd, tx);
                }),
        );
    }
    empty
}
