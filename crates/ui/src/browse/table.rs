//! Rows, columns, and panels drawn by the browse screen.

use crate::components::Tip;
use crate::theme::Pad;
use crate::theme::Space;
use ranki_model::Id;
use rune::{Align, Color, El, Span, TextStyle, Tx, el, rich, row, text};

use super::{
    BrowseSort,
    actions::{
        edit_card, long_press_card, open_card_menu, open_deck_menu,
        press_point, set_sort, tap_card, toggle_group,
    },
    data::{BrowseEntry, BrowseGroup, BrowserRow, LEECH_TAG},
    metrics::{
        BUTTON_SIZE, CARD_INDENT, HEADER_ROW_HEIGHT, MARKER_WIDTH,
        MOBILE_CARD_INDENT, NAME_GAP, ROW_GAP, ROW_MIN_HEIGHT, ROW_PAD_LEFT,
        ROW_PAD_RIGHT, SUB_STEP, TILE_ICON_SIZE, TILE_SIZE,
        TILE_SMALL_ICON_SIZE, TILE_SMALL_SIZE,
    },
};
use crate::icons::{
    DECK_BOOK, DECK_CHEVRON_DOWN, DECK_CHEVRON_RIGHT, DECK_LAYERS, MORE,
};
use crate::{
    app::{DeckRowHit, RowHit, State as AppState, UiAction, dispatch},
    components::{self, Tone},
    icons,
    theme::{self, Bordered, Style},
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
        .color(colors.subtext)
        .truncate()
        .help_when_truncated(label.to_owned());
    match width {
        Some(column_width) => cell.w(column_width).align(Align::Start),
        None => cell.grow(1.0).min_w(0.0),
    }
}

/// A header cell that sorts by its column on press. The active sort gains
/// an arrow so the order reads without hovering.
#[expect(
    clippy::too_many_arguments,
    reason = "a sortable header needs its key, label, width, palette, and sort state"
)]
fn sortable_header_cell(
    key: &str,
    label: &str,
    width: Option<f32>,
    colors: theme::Palette,
    sort_key: BrowseSort,
    active: BrowseSort,
    descending: bool,
) -> El {
    let shown = if active == sort_key {
        if descending {
            format!("{label} v")
        } else {
            format!("{label} ^")
        }
    } else {
        label.to_owned()
    };
    header_cell(key, &shown, width, colors)
        .cursor(rune::Cursor::Pointer)
        .tip(match sort_key {
            BrowseSort::Field => "Sort by name. Press again to reverse the order.",
            BrowseSort::Due => "Sort by due date. Press again to reverse the order.",
            BrowseSort::Interval => {
                "Sort by interval. Press again to reverse the order."
            }
            BrowseSort::Reps => {
                "Sort by repetitions, meaning how many times a card was answered. \
                 Press again to reverse the order."
            }
        })
        .on_press_tx(move |state: &mut AppState, _tx: &mut Tx| {
            set_sort(state, sort_key);
        })
}

#[expect(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "the header needs its widths, palette, stickiness, and sort state"
)]
pub(super) fn header_row(
    columns: (f32, f32, f32, f32, f32),
    colors: theme::Palette,
    sticky: bool,
    sort: BrowseSort,
    descending: bool,
) -> El {
    let wide = columns.0 > 0.0;
    // NAME sits where a top-level deck name starts: past the chevron, its
    // gap, the tile, and the gap after it. A phone row trades the wide gap
    // and tile for the small ones, so its name starts sooner.
    let name_leading = if wide {
        Space::nearest(BUTTON_SIZE + TILE_SIZE + 2.0 * NAME_GAP.px())
    } else {
        Space::nearest(BUTTON_SIZE + TILE_SMALL_SIZE + 2.0 * ROW_GAP.px())
    };
    let mut header = row()
        .key("browse-header")
        .min_h(HEADER_ROW_HEIGHT)
        .w_full()
        .pad_l(ROW_PAD_LEFT)
        .pad_r(ROW_PAD_RIGHT)
        .gap_by(ROW_GAP)
        .items_center()
        .fill(colors.crust)
        .child(
            sortable_header_cell(
                "browse-name-header",
                "NAME",
                None,
                colors,
                BrowseSort::Field,
                sort,
                descending,
            )
            .pad_l(name_leading),
        );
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
    header = header.child(sortable_header_cell(
        "browse-due-header",
        "DUE",
        Some(columns.1),
        colors,
        BrowseSort::Due,
        sort,
        descending,
    ));
    if wide {
        header = header
            .child(sortable_header_cell(
                "browse-interval-header",
                "INTERVAL",
                Some(columns.2),
                colors,
                BrowseSort::Interval,
                sort,
                descending,
            ))
            .child(sortable_header_cell(
                "browse-reps-header",
                "REPS",
                Some(columns.3),
                colors,
                BrowseSort::Reps,
                sort,
                descending,
            ));
    }
    header.child(el().key("browse-actions-header").w(columns.4))
}

fn marker(x: f32, colors: theme::Palette) -> El {
    el().absolute(x, 0.0)
        .w(MARKER_WIDTH)
        .h_full()
        .fill(colors.surface0)
        .a11y_hidden()
}

/// A depth as a count of indent steps.
fn steps(depth: usize) -> f32 {
    f32::from(u16::try_from(depth).unwrap_or(u16::MAX))
}

/// How far in a group row at this depth sits. Every level steps the same
/// amount, so the rules stay evenly spaced no matter how deep a deck is.
fn group_indent(depth: usize) -> f32 {
    SUB_STEP * steps(depth)
}

/// How far in a card whose deck is this deep sits. It steps with its deck,
/// on top of the base offset a top level card starts at.
fn card_indent(wide: bool, depth: usize) -> f32 {
    let base = if wide {
        CARD_INDENT.px()
    } else {
        MOBILE_CARD_INDENT.px()
    };
    base + SUB_STEP * steps(depth)
}

/// X of the rule that marks where one level of nesting starts: the middle
/// of that level's chevron.
fn rule_x(level: usize) -> f32 {
    ROW_PAD_LEFT.px() + group_indent(level) + BUTTON_SIZE * 0.5
}

/// Every level a row hangs from, so a deck three levels down shows the chain.
const fn rule_count(depth: usize) -> usize {
    depth.saturating_add(1)
}

fn deck_tile(glyph: &'static rune::Icon, small: bool, hue: Color) -> El {
    let (size, rounding, icon_size) = if small {
        (
            TILE_SMALL_SIZE,
            theme::Rounding::Control,
            TILE_SMALL_ICON_SIZE,
        )
    } else {
        (TILE_SIZE, theme::Rounding::Control, TILE_ICON_SIZE)
    };
    row()
        .size(size, size)
        .rounded(rounding)
        .fill(theme::alpha(hue, 0.16))
        .items_center()
        .justify_center()
        .child(components::icon(glyph, icon_size, hue))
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

/// The three-dot button a deck row carries, as the decks screen draws it: it
/// opens the deck menu lit, so the button holds its open shade while the
/// menu is up. A group with no deck of its own keeps the empty cell.
#[expect(
    clippy::too_many_arguments,
    reason = "a row action is its deck, shade, width, and palette"
)]
fn deck_action(
    deck_id: Option<Id>,
    lit: bool,
    width: f32,
    colors: theme::Palette,
) -> El {
    let Some(id) = deck_id else {
        return el().w(width);
    };
    let shades = components::Shades {
        border: theme::alpha(colors.text, 0.0),
        fill: if lit {
            theme::alpha(colors.mauve, 0.16)
        } else {
            Color::TRANSPARENT
        },
        ink: colors.subtext,
        hover: colors.surface0,
        press: theme::blend(colors.surface0, colors.surface1, 0.5),
        focus: colors.mauve,
    };
    row().w(width).child(components::pressable(
        shades,
        row()
            .key(format!("browse-deck-menu-{id}-trigger"))
            .size(BUTTON_SIZE, BUTTON_SIZE)
            .items_center()
            .justify_center()
            .rounded(theme::Rounding::Control)
            .fill(shades.fill)
            .role("button")
            .label("Deck actions")
            .tip("Open deck actions")
            .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                let at = tx.press_point().map(|press| press.window());
                open_deck_menu(state, id, at, true);
            })
            // Opens on press down, like the row's right click.
            .press_on_down()
            .child(components::icon(&MORE, TILE_ICON_SIZE, colors.subtext)),
    ))
}
/// The fill a row lifts to under the pointer, the shade the deck table uses.
/// A row that paints nothing lifts from the table's own background.
fn row_hover_fill(fill: Color, colors: theme::Palette) -> Color {
    let rest = if fill.a > 0.0 { fill } else { colors.base };
    theme::blend(rest, colors.surface1, 0.5)
}

#[expect(
    clippy::too_many_lines,
    reason = "one deck row builds the chevron, tile, name, and grid cells"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "group rows need their content, columns, palette, and fold offset"
)]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the menu shade and the fold animation are independent row properties"
)]
pub(super) fn group_row(
    group: &BrowseGroup,
    deck_id: Option<Id>,
    menu_lit: bool,
    columns: (f32, f32, f32, f32, f32),
    colors: theme::Palette,
    fold_offset: f32,
    animations: bool,
) -> El {
    let wide = columns.0 > 0.0;
    let path = group.path.clone();
    let toggle_path = group.path.clone();
    let chevron_path = group.path.clone();
    let chevron_label = group.path.clone();
    let depth = group.path.matches("::").count();
    let sub = depth > 0;
    let indent = group_indent(depth);
    let name_gap = if wide { NAME_GAP.px() } else { ROW_GAP.px() };
    let glyph = if group.has_children {
        &DECK_LAYERS
    } else {
        &DECK_BOOK
    };
    let fill = group_fill(group, sub, colors);
    let chevron_shades = components::Shades {
        border: theme::alpha(colors.text, 0.0),
        fill: Color::TRANSPARENT,
        ink: colors.subtext,
        hover: colors.surface0,
        press: Color::TRANSPARENT,
        focus: colors.mauve,
    };
    let name = text(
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
    .help_when_truncated(group.path.clone())
    .w_full()
    .min_w(24.0);
    let mut first = row()
        .grow(1.0)
        .min_w(0.0)
        .gap_by(Space::nearest(name_gap))
        .items_center()
        .child(components::pressable(
            chevron_shades,
            row()
                .size(BUTTON_SIZE, BUTTON_SIZE)
                .items_center()
                .justify_center()
                .rounded(theme::Rounding::Control)
                .fill(Color::TRANSPARENT)
                .role("button")
                .label(format!(
                    "{} deck {chevron_label}",
                    if group.expanded { "Collapse" } else { "Expand" }
                ))
                .tip(format!(
                    "{} deck {chevron_label}",
                    if group.expanded { "Collapse" } else { "Expand" }
                ))
                .on_press_tx(move |state: &mut AppState, tx| {
                    toggle_group(state, &chevron_path, tx);
                })
                .child(components::icon(
                    if group.expanded {
                        &DECK_CHEVRON_DOWN
                    } else {
                        &DECK_CHEVRON_RIGHT
                    },
                    TILE_ICON_SIZE,
                    colors.subtext,
                )),
        ))
        .child(deck_tile(
            glyph,
            sub || !wide,
            theme::deck_hue(&group.path, colors),
        ))
        .child(name);
    if depth > 0 {
        first = first.pad_l(Space::nearest(indent));
    }
    let mut line = row()
        .key(format!("browse-group-{path}"))
        .min_h(ROW_MIN_HEIGHT)
        .w_full()
        .pad_l(ROW_PAD_LEFT)
        .pad_r(ROW_PAD_RIGHT)
        .gap_by(ROW_GAP)
        .items_center()
        .fill(fill)
        .hover_fill(row_hover_fill(fill, colors))
        .rim_on(theme::Edge::Top, colors.surface0)
        .focus_ring(2.0, 2.0, colors.mauve)
        .cursor(rune::Cursor::Pointer)
        .role("button")
        .label(format!("Toggle deck {path}"))
        .on_press_tx(move |state: &mut AppState, tx| {
            toggle_group(state, &toggle_path, tx);
        })
        .child(first);
    // A group with no deck of its own, a parent the cards sit under, has no
    // menu, as on the decks screen. The tag lets the table's own press pick
    // route a right click here to the deck menu instead of the card menu.
    if let Some(id) = deck_id {
        line = line
            .on_secondary_press(move |state: &mut AppState, press, _tx| {
                open_deck_menu(state, id, Some(press), false);
            })
            .data(DeckRowHit(id));
    }
    if wide {
        let label = format!("{} cards", group.count);
        line = line.child(
            text(label.clone())
                .font(theme::TEXT_CAPTION)
                .color(colors.subtext)
                .w(columns.0)
                .align(Align::Start)
                .truncate()
                .help_when_truncated(label),
        );
    }
    line = line
        .child(el().w(columns.1))
        .child(el().w(columns.2))
        .child(el().w(columns.3))
        .child(deck_action(deck_id, menu_lit, columns.4, colors));
    for level in 0..depth {
        line = line.child(marker(rule_x(level), colors));
    }
    components::fold::row(line, fold_offset, animations)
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
    let element = rich(content, spans)
        .key(format!("browse-question-{id}"))
        .font(TextStyle::new(14.0, 400.0).lh(QUESTION_LINE_HEIGHT))
        .color(colors.text)
        .pad_y(Space::GROUP)
        .wrap_anywhere()
        .grow(1.0)
        .min_w(24.0);
    if row_data.occlusion {
        element.tip("Image occlusion card. Part of the picture is hidden until the answer.")
    } else {
        element
    }
}

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::fn_params_excessive_bools,
    reason = "one card row builds the question, cells, and action button"
)]
pub(super) fn card_row(
    id: Id,
    row_data: &BrowserRow,
    active: bool,
    columns: (f32, f32, f32, f32, f32),
    colors: theme::Palette,
    fold_offset: f32,
    animations: bool,
) -> El {
    let wide = columns.0 > 0.0;
    let question = row_data.question.clone();
    let note_id = row_data.note.id;
    let depth = row_data.deck.matches("::").count();
    let pad_left = ROW_PAD_LEFT.px() + card_indent(wide, depth);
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
        .min_h(ROW_MIN_HEIGHT)
        .w_full()
        .pad_l(Space::nearest(pad_left))
        .pad_r(ROW_PAD_RIGHT)
        .gap_by(ROW_GAP)
        .items_center()
        .fill(fill)
        .hover_fill(row_hover_fill(fill, colors))
        .rim_on(theme::Edge::Top, colors.surface0)
        .focus_ring(2.0, 2.0, colors.mauve)
        .cursor(rune::Cursor::Pointer)
        .role("button")
        .label(label)
        .checked(active)
        .on_press_tx(move |state: &mut AppState, tx| {
            tap_card(state, id, tx);
        })
        .on_secondary_press(move |state: &mut AppState, press, _tx| {
            // At a phone width this press is a touch long-press, which enters
            // touch selection mode. Wider windows keep the right-click menu.
            if theme::is_mobile_width(state.width) {
                long_press_card(state, id);
            } else {
                open_card_menu(state, id, press);
            }
        })
        .on_double_press_tx(move |state: &mut AppState, tx: &mut Tx| {
            // A double press whose taps toggled in touch selection mode
            // must not edit: the mode may already have ended by the second
            // tap when it toggled the last selected card out.
            let toggled = state.browse.toggled_tap;
            state.browse.toggled_tap = false;
            let selecting_now =
                state.browse.selecting && theme::is_mobile_width(state.width);
            if !toggled && !selecting_now {
                edit_card(state, id, note_id, tx);
            }
        })
        .data(RowHit(id))
        .child(question_element(id, row_data, colors));
    if wide {
        line = line.child(el().w(columns.0));
    }
    if row_data.leech {
        line = line.child(
            components::keycap_tinted(colors.peach, LEECH_TAG)
                .key(format!("browse-leech-{id}"))
                .a11y_hidden()
                .tip("A card you keep forgetting, tagged leech."),
        );
    }
    line = line.child(
        text(row_data.due.clone())
            .key(format!("browse-due-{id}"))
            .font(theme::text_style(13.0, 600.0))
            .color(if active { colors.mauve } else { colors.text })
            .w(columns.1)
            .align(Align::Start)
            .truncate()
            .help_when_truncated(row_data.due.clone()),
    );
    if wide {
        let interval = if row_data.interval > 0 {
            theme::interval_label(row_data.interval)
        } else {
            String::from("-")
        };
        let reps = row_data.reps.to_string();
        line = line
            .child(
                text(interval.clone())
                    .key(format!("browse-interval-{id}"))
                    .font(theme::text_style(13.0, 600.0))
                    .color(colors.text)
                    .w(columns.2)
                    .align(Align::Start)
                    .truncate()
                    .help_when_truncated(interval),
            )
            .child(
                text(reps.clone())
                    .key(format!("browse-reps-{id}"))
                    .font(theme::text_style(13.0, 600.0))
                    .color(colors.text)
                    .w(columns.3)
                    .align(Align::Start)
                    .truncate()
                    .help_when_truncated(reps),
            );
    }
    line = line
        .child(
            row().w(columns.4).child(components::pressable(
                menu_shades,
                row()
                    .key(format!("browse-menu-{id}"))
                    .size(BUTTON_SIZE, BUTTON_SIZE)
                    .items_center()
                    .justify_center()
                    .rounded(theme::Rounding::Control)
                    .fill(Color::TRANSPARENT)
                    .role("button")
                    .label("Card actions")
                    .tip("Open card actions")
                    .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                        let at = press_point(state, tx);
                        open_card_menu(state, id, at);
                    })
                    // Opens on press down, like the row's right click.
                    .press_on_down()
                    .child(components::icon(
                        &MORE,
                        TILE_ICON_SIZE,
                        colors.subtext,
                    )),
            )),
        )
        .children(
            (0..rule_count(depth)).map(|level| marker(rule_x(level), colors)),
        );
    components::fold::row(line, fold_offset, animations)
}

/// How far each visible row sits toward its deck header when that deck opens
/// or closes.
pub(super) fn row_offsets(state: &AppState) -> Vec<f32> {
    let hits = &state.browse.hits;
    components::fold::offsets(
        state.browse.entries.iter().map(|entry| match entry {
            BrowseEntry::Group(group) => (group.path.as_str(), true),
            BrowseEntry::Card { row } => (
                hits.get(*row).map_or("", |hit| hit.deck_path.as_str()),
                false,
            ),
        }),
        ROW_MIN_HEIGHT,
    )
}

pub(super) fn empty_state(
    state: &AppState,
    style: Style,
    problem: Option<&str>,
) -> El {
    // The panel describes the query behind the hits, so clearing a search
    // keeps it until the unfiltered results land. A hit list whose query was
    // dropped with the cache, or a field that still holds text, keeps it too.
    let filtered = state
        .browse
        .query
        .as_deref()
        .is_some_and(|query| !query.trim().is_empty())
        || !state.browse.search.text.trim().is_empty();
    let (title, detail) = match problem {
        Some(message) => ("Could not search", message),
        None if filtered => ("No cards match", ""),
        None => (
            "No cards yet",
            "Add a card to start browsing your collection",
        ),
    };
    let glyph = if problem.is_some() {
        &icons::INFO
    } else {
        &icons::CARD_BASIC
    };
    let clear_search = || {
        components::button(style, Tone::Neutral, &icons::X, "Clear search")
            .key("browse-empty-clear")
            .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                dispatch(state, UiAction::ClearBrowseSearch, tx);
            })
    };
    let action = if problem.is_some() {
        (!state.browse.search.text.trim().is_empty()).then(clear_search)
    } else if filtered {
        Some(clear_search())
    } else {
        Some(
            components::button(style, Tone::Primary, &icons::PLUS, "Add card")
                .key("browse-empty-add")
                .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                    dispatch(state, UiAction::OpenAdd, tx);
                }),
        )
    };
    components::empty_state(style, "browse-empty", glyph, title, detail, action)
        .grow(1.0)
}

#[cfg(test)]
mod tests {
    use super::{
        MARKER_WIDTH, ROW_PAD_LEFT, card_indent, group_indent, rule_count,
        rule_x,
    };

    #[test]
    fn every_level_steps_by_the_same_amount() {
        for depth in 0_usize..16 {
            let next = depth.saturating_add(1);
            assert_eq!(group_indent(next) - group_indent(depth), 16.0);
            assert_eq!(rule_x(next) - rule_x(depth), 16.0);
            assert_eq!(
                card_indent(true, next) - card_indent(true, depth),
                16.0
            );
            assert_eq!(
                card_indent(false, next) - card_indent(false, depth),
                16.0
            );
            let last = rule_count(depth).saturating_sub(1);
            let last_rule_end = rule_x(last) + MARKER_WIDTH;
            assert!(
                last_rule_end <= ROW_PAD_LEFT.px() + card_indent(true, depth)
            );
            assert!(
                last_rule_end <= ROW_PAD_LEFT.px() + card_indent(false, depth)
            );
        }
    }
}
