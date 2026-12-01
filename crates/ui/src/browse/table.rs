//! Rows, columns, and panels drawn by the browse screen.

use ranki_model::Id;
use rune::{Align, Color, El, Span, TextStyle, Tx, col, el, rich, row, text};

use super::{
    actions::{
        open_card_menu, press_point, select_card, toggle_card, toggle_group,
    },
    collapse::{COLLAPSE_MOTION, row_exit},
    data::{BrowseGroup, BrowserRow, LEECH_TAG},
    icons::{BOOK, CHEVRON_DOWN, CHEVRON_RIGHT, LAYERS, MORE},
    metrics::{
        BUTTON_RADIUS, BUTTON_SIZE, CARD_INDENT, CARD_MARKER_X,
        CHECKBOX_ICON_SIZE, CHECKBOX_RADIUS, CHECKBOX_SIZE, HEADER_ROW_HEIGHT,
        MARKER_WIDTH, MARKER_X, MOBILE_CARD_INDENT, MOBILE_CARD_MARKER_X,
        MOBILE_MARKER_X, MOBILE_SUB_INDENT, NAME_GAP, ROW_GAP, ROW_MIN_HEIGHT,
        ROW_PAD_LEFT, ROW_PAD_RIGHT, SUB_INDENT, TILE_ICON_SIZE, TILE_RADIUS,
        TILE_SIZE, TILE_SMALL_ICON_SIZE, TILE_SMALL_RADIUS, TILE_SMALL_SIZE,
    },
};
use crate::{
    app::{State as AppState, UiAction, dispatch},
    components::{self, ButtonTone},
    icons::CHECK,
    theme::{self, Style},
};

const QUESTION_LINE_HEIGHT: f32 = 19.6;
const SELECTED_DARK: &str = "#241f33";
const OPEN_SUB_DARK: &str = "#262637";
const SELECTED_LIGHT_MIX: f32 = 0.14;

#[expect(
    clippy::too_many_arguments,
    reason = "a header cell needs its key, label, width, and palette"
)]
fn header_cell(
    key: &str,
    label: &str,
    width: Option<f32>,
    colors: theme::Palette,
) -> El {
    let cell = text(label)
        .key(key)
        .font(theme::text_style(12.0, 600.0).tracking(0.72))
        .color(colors.subtext);
    match width {
        Some(column_width) => cell.w(column_width).align(Align::End),
        None => cell.grow(1.0).min_w(0.0).pl(ROW_PAD_LEFT),
    }
}

pub(super) fn header_row(
    columns: (f32, f32, f32),
    colors: theme::Palette,
    sticky: bool,
) -> El {
    let wide = columns.0 > 0.0;
    let mut header = row()
        .key("browse-header")
        .min_h(HEADER_ROW_HEIGHT)
        .w_full()
        .pl(ROW_PAD_LEFT)
        .pr(ROW_PAD_RIGHT)
        .gap(ROW_GAP)
        .items_center()
        .fill(colors.crust)
        .child(header_cell("browse-name-header", "NAME", None, colors));
    if sticky {
        header = header.sticky_top(0.0);
    }
    if wide {
        header = header.child(header_cell(
            "browse-cards-header",
            "CARDS",
            Some(columns.0),
            colors,
        ));
    }
    header
        .child(header_cell(
            "browse-due-header",
            "DUE",
            Some(columns.1),
            colors,
        ))
        .child(el().key("browse-actions-header").w(columns.2))
}

fn marker(x: f32, colors: theme::Palette) -> El {
    el().absolute(x, 0.0)
        .w(MARKER_WIDTH)
        .h_full()
        .fill(colors.surface0)
        .a11y_hidden()
}

fn deck_tile(
    glyph: &'static rune::Icon,
    small: bool,
    colors: theme::Palette,
) -> El {
    let (size, radius, icon_size) = if small {
        (TILE_SMALL_SIZE, TILE_SMALL_RADIUS, TILE_SMALL_ICON_SIZE)
    } else {
        (TILE_SIZE, TILE_RADIUS, TILE_ICON_SIZE)
    };
    row()
        .size(size, size)
        .radius(radius)
        .fill(theme::alpha(colors.mauve, 0.16))
        .items_center()
        .justify_center()
        .child(components::icon(glyph, icon_size, colors.mauve))
}

fn subdeck_label(count: usize) -> String {
    let noun = if count == 1 { "subdeck" } else { "subdecks" };
    format!("{count} {noun}")
}

fn group_fill(group: &BrowseGroup, sub: bool, colors: theme::Palette) -> Color {
    if sub && !group.expanded {
        return colors.mantle;
    }
    if sub {
        if colors.base.r < 0.5 {
            return theme::parse_hex_color(OPEN_SUB_DARK)
                .unwrap_or(colors.mantle);
        }
        return theme::blend(colors.base, colors.mauve, 0.10);
    }
    if group.expanded {
        colors.surface0
    } else {
        Color::TRANSPARENT
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one deck row builds the chevron, tile, name, and grid cells"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "group rows need their content, columns, palette, and exit offset"
)]
pub(super) fn group_row(
    group: &BrowseGroup,
    columns: (f32, f32, f32),
    colors: theme::Palette,
    exit_offset: f32,
) -> El {
    let wide = columns.0 > 0.0;
    let path = group.path.clone();
    let toggle_path = group.path.clone();
    let chevron_path = group.path.clone();
    let chevron_label = group.path.clone();
    let sub = group.path.contains("::");
    let (sub_indent, marker_x) = if wide {
        (SUB_INDENT, MARKER_X)
    } else {
        (MOBILE_SUB_INDENT, MOBILE_MARKER_X)
    };
    let name_gap = if wide { NAME_GAP } else { ROW_GAP };
    let glyph = if group.has_children { &LAYERS } else { &BOOK };
    let fill = group_fill(group, sub, colors);
    let chevron_shades = components::Shades {
        border: theme::alpha(colors.text, 0.0),
        fill: Color::TRANSPARENT,
        ink: colors.subtext,
        hover: colors.surface0,
        press: Color::TRANSPARENT,
        focus: colors.mauve,
    };
    let mut name = text(
        group
            .path
            .rsplit("::")
            .next()
            .unwrap_or(&group.path)
            .to_owned(),
    )
    .key(format!("browse-group-name-{}", group.path))
    .font(theme::text_style(15.0, if sub { 500.0 } else { 600.0 }))
    .color(colors.text)
    .truncate()
    .w_full()
    .min_w(24.0);
    if group.subdecks > 0 {
        name = col().grow(1.0).min_w(0.0).child(name).child(
            text(subdeck_label(group.subdecks))
                .font(theme::TEXT_CAPTION)
                .color(colors.subtext)
                .mt(1.0),
        );
    }
    let mut first = row()
        .grow(1.0)
        .min_w(0.0)
        .gap(name_gap)
        .items_center()
        .child(components::pressable(
            chevron_shades,
            row()
                .size(BUTTON_SIZE, BUTTON_SIZE)
                .items_center()
                .justify_center()
                .radius(BUTTON_RADIUS)
                .fill(Color::TRANSPARENT)
                .role("button")
                .label(format!(
                    "{} deck {chevron_label}",
                    if group.expanded { "Collapse" } else { "Expand" }
                ))
                .on_press_tx(move |state: &mut AppState, tx| {
                    toggle_group(state, &chevron_path, tx);
                })
                .child(components::icon(
                    if group.expanded {
                        &CHEVRON_DOWN
                    } else {
                        &CHEVRON_RIGHT
                    },
                    TILE_ICON_SIZE,
                    colors.subtext,
                )),
        ))
        .child(deck_tile(glyph, sub || !wide, colors))
        .child(name);
    if sub {
        first = first.pl(sub_indent);
    }
    let mut line = row()
        .key(format!("browse-group-{path}"))
        .transition(row_exit(exit_offset))
        .fold_glide(COLLAPSE_MOTION)
        .min_h(ROW_MIN_HEIGHT)
        .w_full()
        .pl(ROW_PAD_LEFT)
        .pr(ROW_PAD_RIGHT)
        .gap(ROW_GAP)
        .items_center()
        .fill(fill)
        .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface0)
        .focus_ring(2.0, 2.0, colors.mauve)
        .cursor(rune::Cursor::Pointer)
        .role("button")
        .label(format!("Toggle deck {path}"))
        .on_press_tx(move |state: &mut AppState, tx| {
            toggle_group(state, &toggle_path, tx);
        })
        .child(first);
    if wide {
        line = line.child(
            text(format!("{} cards", group.count))
                .font(theme::TEXT_CAPTION)
                .color(colors.subtext)
                .w(columns.0)
                .align(Align::End),
        );
    }
    line = line.child(el().w(columns.1)).child(el().w(columns.2));
    if sub {
        line = line.child(marker(marker_x, colors));
    }
    line
}

fn selected_fill(colors: theme::Palette) -> Color {
    if colors.base.r < 0.5 {
        theme::parse_hex_color(SELECTED_DARK).unwrap_or(colors.crust)
    } else {
        theme::blend(colors.base, colors.mauve, SELECTED_LIGHT_MIX)
    }
}

fn question_element(
    id: Id,
    row_data: &BrowserRow,
    colors: theme::Palette,
) -> El {
    let mut content = row_data.question.clone();
    let mut spans = Vec::new();
    let marks = row_data.occlusion.then_some("Occlusion").into_iter();
    for label in marks {
        content.push(' ');
        let start = content.len();
        content.push('(');
        content.push_str(label);
        content.push(')');
        spans.push(Span::new(start, content.len()).color(colors.subtext));
    }
    rich(content, spans)
        .key(format!("browse-question-{id}"))
        .font(TextStyle::new(14.0, 400.0).lh(QUESTION_LINE_HEIGHT))
        .color(colors.text)
        .py(8.0)
        .wrap_anywhere()
        .grow(1.0)
        .min_w(24.0)
}

/// A square selection box. Callers attach the press that toggles it.
#[expect(
    clippy::too_many_arguments,
    reason = "a checkbox needs its key, state, palette, and label"
)]
pub(super) fn checkbox(
    key: impl Into<String>,
    checked: bool,
    colors: theme::Palette,
    label: impl Into<String>,
) -> El {
    let mut cell = row()
        .key(key)
        .size(CHECKBOX_SIZE, CHECKBOX_SIZE)
        .radius(CHECKBOX_RADIUS)
        .border(
            1.5,
            if checked {
                colors.mauve
            } else {
                colors.surface1
            },
        )
        .fill(if checked {
            colors.mauve
        } else {
            Color::TRANSPARENT
        })
        .items_center()
        .justify_center()
        .role("checkbox")
        .label(label)
        .checked(checked)
        .cursor(rune::Cursor::Pointer);
    if checked {
        cell = cell.child(components::icon(
            &CHECK,
            CHECKBOX_ICON_SIZE,
            colors.base,
        ));
    }
    cell
}

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "one card row builds the question, cells, and action button"
)]
pub(super) fn card_row(
    id: Id,
    row_data: &BrowserRow,
    active: bool,
    columns: (f32, f32, f32),
    colors: theme::Palette,
    exit_offset: f32,
) -> El {
    let wide = columns.0 > 0.0;
    let question = row_data.question.clone();
    let (card_indent, marker_x, card_marker_x) = if wide {
        (CARD_INDENT, MARKER_X, CARD_MARKER_X)
    } else {
        (MOBILE_CARD_INDENT, MOBILE_MARKER_X, MOBILE_CARD_MARKER_X)
    };
    // On a phone the selection box sits in the card's indent gutter, so the
    // question keeps the width it has without one.
    let pad_left = if wide {
        ROW_PAD_LEFT + card_indent
    } else {
        (ROW_PAD_LEFT + card_indent - CHECKBOX_SIZE - ROW_GAP).max(0.0)
    };
    let fill = if active {
        selected_fill(colors)
    } else {
        colors.crust
    };
    let label = if row_data.leech {
        format!("Select card {question}, leech")
    } else {
        format!("Select card {question}")
    };
    let menu_shades = components::Shades {
        border: theme::alpha(colors.text, 0.0),
        fill: Color::TRANSPARENT,
        ink: colors.overlay,
        hover: colors.surface0,
        press: Color::TRANSPARENT,
        focus: colors.mauve,
    };
    let mut line = row()
        .key(format!("browse-row-{id}"))
        .transition(row_exit(exit_offset))
        .fold_glide(COLLAPSE_MOTION)
        .min_h(ROW_MIN_HEIGHT)
        .w_full()
        .pl(pad_left)
        .pr(ROW_PAD_RIGHT)
        .gap(ROW_GAP)
        .items_center()
        .fill(fill)
        .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface0)
        .focus_ring(2.0, 2.0, colors.mauve)
        .cursor(rune::Cursor::Pointer)
        .role("button")
        .label(label)
        .on_press_tx(move |state: &mut AppState, tx| {
            select_card(state, id, tx);
        })
        .on_secondary_press(move |state: &mut AppState, press, _tx| {
            open_card_menu(state, id, press);
        })
        .child(
            checkbox(
                format!("browse-check-{id}"),
                active,
                colors,
                format!("Select {question}"),
            )
            .on_press_tx(
                move |state: &mut AppState, _tx: &mut Tx| {
                    toggle_card(state, id);
                },
            ),
        )
        .child(question_element(id, row_data, colors));
    if wide {
        line = line.child(el().w(columns.0));
    }
    if row_data.leech {
        line = line.child(
            components::keycap_tinted(colors.peach, LEECH_TAG)
                .key(format!("browse-leech-{id}"))
                .a11y_hidden(),
        );
    }
    line = line
        .child(
            text(row_data.due.clone())
                .key(format!("browse-due-{id}"))
                .font(theme::text_style(13.0, 600.0))
                .color(if active { colors.mauve } else { colors.text })
                .w(columns.1)
                .align(Align::End),
        )
        .child(
            row().w(columns.2).child(components::pressable(
                menu_shades,
                row()
                    .key(format!("browse-menu-{id}"))
                    .size(BUTTON_SIZE, BUTTON_SIZE)
                    .items_center()
                    .justify_center()
                    .radius(BUTTON_RADIUS)
                    .fill(Color::TRANSPARENT)
                    .role("button")
                    .label("Card actions")
                    .help("Click to manage card")
                    .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                        let at = press_point(state, tx);
                        open_card_menu(state, id, at);
                    })
                    .child(components::icon(
                        &MORE,
                        TILE_ICON_SIZE,
                        colors.subtext,
                    )),
            )),
        )
        .child(marker(marker_x, colors))
        .child(marker(card_marker_x, colors));
    line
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
        .py(12.0)
        .child(
            text(title)
                .font(theme::text_style(18.0, 600.0))
                .color(colors.text),
        )
        .child(
            text(detail.to_owned())
                .font(theme::TEXT_CAPTION)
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
