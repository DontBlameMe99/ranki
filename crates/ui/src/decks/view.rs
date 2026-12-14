use crate::components::Tip;
use std::{borrow::Cow, collections::HashSet, sync::Arc};

use crate::theme::Pad;
use crate::theme::Space;
use ranki_model::{Deck, DeckStats};
use rune::{
    El, GrowthSpec, PointerButton, PointerEvent, PointerPress, TextEdit, Tx,
    col, el, row, text,
};

use crate::{
    app::{RowHit, State as AppState, on_row},
    components::{self, Tone, toolbar_button},
    exam, icons,
    theme::{self, Bordered, Style},
};

use super::{
    State,
    actions::{on_search_change, open_create, open_menu, study, toggle_deck},
    tree::{DeckRow, build_rows},
};

const ROW_HEIGHT_ESTIMATE: f32 = 60.0;
const TOP_ROW_HEIGHT: f32 = 68.0;
const SUB_ROW_HEIGHT: f32 = 56.0;

const fn row_height(depth: usize) -> f32 {
    if depth == 0 {
        TOP_ROW_HEIGHT
    } else {
        SUB_ROW_HEIGHT
    }
}
const ROW_PAD_LEFT: Space = Space::BLOCK;
const ROW_PAD_RIGHT: Space = Space::RELATED;
const CHEVRON_COLUMN: f32 = 44.0;
const DECK_TILE: f32 = 36.0;
const INDENT_STEP: f32 = 16.0;
const GUIDE_WIDTH: f32 = 2.0;
const NAME_MIN_WIDTH: f32 = 96.0;
const COMPACT_NAME_MIN_WIDTH: f32 = 72.0;

impl State {
    pub(super) fn sync_rows(&self, state: &AppState) {
        if !self.dirty.get() {
            return;
        }
        let query = state.decks_ui.search.text.trim().to_lowercase();
        let rows =
            visible_rows(&state.decks, &self.stats, &state.expanded, &query);
        *self.offsets.borrow_mut() = Arc::from(components::fold::offsets(
            rows.iter().map(|row| (row.path.as_str(), true)),
            SUB_ROW_HEIGHT,
        ));
        *self.rows.borrow_mut() = rows;
        self.dirty.set(false);
    }

    pub(super) fn table(
        &self,
        state: &AppState,
        style: Style,
        compact: bool,
        content: f32,
    ) -> El {
        let colors = style.colors;
        self.sync_rows(state);
        let count = self.rows.borrow().len();
        if count == 0 {
            return if state.startup_load.pending() {
                pending(style)
            } else {
                empty(state, style)
            };
        }
        let columns = Columns::for_width(content, compact);
        let mut header = row()
            .w_full()
            .min_h(48.0)
            .items_center()
            .pad_l(ROW_PAD_LEFT)
            .pad_r(ROW_PAD_RIGHT)
            .gap_by(Space::GROUP)
            .fill(colors.crust)
            .child(
                row().h(48.0).grow(1.0).min_w(0.0).child(
                    text("DECK")
                        .font(theme::text_style(12.0, 600.0).tracking(0.72))
                        .color(colors.subtext)
                        .absolute(CHEVRON_COLUMN + Space::RELATED.px(), 16.5),
                ),
            );
        if !compact {
            header = header
                .child(header_cell("NEW", colors.blue, columns.new))
                .child(header_cell("LEARNING", colors.red, columns.learning))
                .child(header_cell("REVIEW", colors.green, columns.review));
        }
        header = header.child(el().w(columns.action));
        let mut table = col()
            .w_full()
            .rounded(theme::Rounding::Panel)
            .fill(colors.base)
            .clipped(theme::Rounding::Panel)
            .child(header)
            .on_any_press(
                move |_state: &mut AppState,
                      button: PointerButton,
                      press: PointerEvent,
                      tx: &mut Tx| {
                    on_row(
                        tx,
                        "decks-table",
                        button,
                        press,
                        move |state, id, at| {
                            open_menu(state, id, Some(at), false);
                        },
                    );
                },
            );
        let offsets = { self.offsets.borrow().clone() };
        let rows = col()
            .key("decks-rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                count,
                ROW_HEIGHT_ESTIMATE,
                |state: &AppState, index| {
                    state
                        .decks_ui
                        .rows
                        .borrow()
                        .get(index)
                        .map_or(Cow::Borrowed("deck-row-missing"), |row| {
                            Cow::Owned(format!("deck-row-{}", row.path))
                        })
                },
                move |state: &AppState, index| {
                    let rows = state.decks_ui.rows.borrow();
                    let offset = offsets.get(index).copied().unwrap_or(0.0);
                    rows.get(index).map_or(el(), |row| {
                        deck_row(state, style, row, columns, offset)
                    })
                },
            )
            .virtual_overscan(0.5, 0.25)
            .virtual_rows_version(self.revision.get());
        let rows = if self.replaced.replace(false) {
            rows.no_scroll_anchor()
        } else {
            rows
        };
        table.push_child(rows);
        col()
            .key("decks-table")
            .w_full()
            .rounded(theme::Rounding::Panel)
            .fill(colors.surface0)
            .pad(Space::INLINE)
            .child(table)
    }
}

fn visible_rows(
    decks: &[Deck],
    stats: &[DeckStats],
    expanded: &HashSet<String>,
    query_lower: &str,
) -> Vec<DeckRow> {
    if query_lower.is_empty() {
        return build_rows(decks, stats, expanded);
    }
    let mut search_expanded = decks
        .iter()
        .map(|deck| deck.name.clone())
        .collect::<HashSet<_>>();
    for deck in decks {
        for (index, _) in deck.name.match_indices("::") {
            if let Some(prefix) = deck.name.get(..index) {
                let _ = search_expanded.insert(prefix.to_owned());
            }
        }
    }
    let rows = build_rows(decks, stats, &search_expanded);
    let mut keep = HashSet::new();
    for row in &rows {
        if row.path.to_lowercase().contains(query_lower) {
            let _ = keep.insert(row.path.as_str());
            for (index, _) in row.path.match_indices("::") {
                if let Some(prefix) = row.path.get(..index) {
                    let _ = keep.insert(prefix);
                }
            }
        }
    }
    rows.iter()
        .filter(|row| keep.contains(row.path.as_str()))
        .cloned()
        .collect()
}

/// Builds one deck row, reusing the subtree while every input it
/// reads is unchanged. The version carries the whole row, the column
/// widths, and the resolved selection, chip, and menu-lit values, so
/// a reused row's handlers (which capture only the deck id and the
/// chevron path, both in the version) cannot go stale.
fn deck_row(
    state: &AppState,
    style: Style,
    deck_row: &DeckRow,
    columns: Columns,
    fold_offset: f32,
) -> El {
    let selected =
        state.decks_ui.cursor.as_deref() == Some(deck_row.path.as_str());
    let chip = exam::chip_label(state, &deck_row.path).map(|label| {
        if theme::is_mobile_width(state.width) {
            chip_days(&label)
        } else {
            label
        }
    });
    let menu_open = deck_row.id.is_some_and(|id| {
        state.decks_ui.menu.is_some_and(|menu| menu.lit_for(id))
    });
    // Two nested 12-tuples: Hash stops at 12 fields per tuple.
    let version = (
        (
            (
                deck_row.id,
                deck_row.path.as_str(),
                deck_row.name.as_str(),
                deck_row.depth,
                deck_row.stats.new_cards,
                deck_row.stats.learning_cards,
                deck_row.stats.review_cards,
                deck_row.stats.total_cards,
                deck_row.has_children,
                deck_row.expanded,
                deck_row.meta.as_str(),
                selected,
            ),
            (
                columns.new.to_bits(),
                columns.learning.to_bits(),
                columns.review.to_bits(),
                columns.action.to_bits(),
                columns.max_indent.to_bits(),
                columns.compact,
                fold_offset.to_bits(),
                style.theme,
                state.width.to_bits(),
                state.animations(),
                menu_open,
                chip.as_deref(),
            ),
        ),
        components::pointer::primary(),
    );
    rune::memo(format!("deck-row-memo-{}", deck_row.path), version, || {
        deck_row_inner(
            state,
            style,
            deck_row,
            columns,
            fold_offset,
            selected,
            chip.as_deref(),
            menu_open,
        )
    })
}
#[expect(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "the memoized row version resolves selection, chip and menu state for the builder"
)]
fn deck_row_inner(
    state: &AppState,
    style: Style,
    deck_row: &DeckRow,
    columns: Columns,
    fold_offset: f32,
    selected: bool,
    chip: Option<&str>,
    menu_open: bool,
) -> El {
    let colors = style.colors;
    let depth = deck_row.depth;
    let row_id = deck_row.id;
    let fill = row_fill(deck_row, colors, selected);
    let shades = components::Shades {
        border: theme::alpha(colors.text, 0.0),
        fill,
        ink: colors.text,
        hover: theme::blend(fill, colors.surface1, 0.5),
        press: theme::blend(fill, colors.surface1, 0.75),
        focus: colors.mauve,
    };
    let line = components::pressable(
        shades,
        row()
            .key(format!("deck-row-{}", deck_row.path))
            .w_full()
            .min_h(row_height(depth))
            .items_center()
            .pad_t(Space::NONE)
            .pad_l(ROW_PAD_LEFT)
            .pad_r(ROW_PAD_RIGHT)
            .gap_by(Space::GROUP)
            .fill(fill)
            .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                if let Some(id) = row_id {
                    study(state, Some(id), tx);
                }
            })
            .on_secondary_press(
                move |state: &mut AppState,
                      press: PointerPress,
                      _tx: &mut Tx| {
                    if let Some(id) = row_id {
                        open_menu(state, id, Some(press), false);
                    }
                },
            ),
    )
    .rim_on(theme::Edge::Top, colors.surface0);
    let line = if row_id.is_some() {
        line.tip("Study this deck. Right-click for deck actions.")
    } else {
        line
    };
    let mut line = components::fold::row(line, fold_offset, state.animations());
    if let Some(id) = row_id {
        line = line.data(RowHit(id));
    }
    let mut drawn = None;
    for level in 1..=depth {
        let x = columns.guide(level);
        if drawn == Some(x) {
            continue;
        }
        drawn = Some(x);
        line = line.child(
            el().pin(Some(x), Some(0.0), None, Some(0.0))
                .w(GUIDE_WIDTH)
                .fill(colors.surface0),
        );
    }
    if selected {
        line = line.child(
            el().pin(Some(0.0), Some(0.0), None, Some(0.0))
                .w(3.0)
                .fill(colors.mauve),
        );
    }
    line = line.child(name_cell(style, deck_row, columns, chip));
    if !columns.compact {
        line = line
            .child(
                count_cell(
                    deck_row.stats.new_cards,
                    colors.blue,
                    columns.new,
                    false,
                    colors,
                )
                .tip("New cards here and in its subdecks, not answered yet."),
            )
            .child(
                count_cell(
                    deck_row.stats.learning_cards,
                    colors.red,
                    columns.learning,
                    false,
                    colors,
                )
                .tip("Learning cards here and in its subdecks, back within minutes."),
            )
            .child(
                count_cell(
                    deck_row.stats.review_cards,
                    colors.green,
                    columns.review,
                    true,
                    colors,
                )
                .tip("Review cards here and in its subdecks, back in days or months."),
            );
    }
    line.child(row_actions(menu_open, style, deck_row, columns))
}

fn name_cell(
    style: Style,
    deck_row: &DeckRow,
    columns: Columns,
    chip: Option<&str>,
) -> El {
    let colors = style.colors;
    let depth = deck_row.depth;
    let indent = columns.indent(depth);
    let mut name = row()
        .items_center()
        .gap_by(Space::RELATED)
        .pad_l(Space::nearest(indent))
        .grow(1.0)
        .min_w(0.0);
    if deck_row.has_children {
        let path = deck_row.path.clone();
        let shades = components::Shades {
            border: theme::alpha(colors.text, 0.0),
            fill: theme::alpha(colors.text, 0.0),
            ink: colors.subtext,
            hover: colors.surface0,
            press: theme::blend(colors.surface0, colors.surface1, 0.5),
            focus: colors.mauve,
        };
        name = name.child(components::pressable(
            shades,
            el().key(format!("decks-chevron-{}", deck_row.path))
                .w(CHEVRON_COLUMN)
                .h(44.0)
                .items_center()
                .justify_center()
                .rounded(theme::Rounding::Control)
                .fill(shades.fill)
                .role("button")
                .label(if deck_row.expanded {
                    "Collapse deck"
                } else {
                    "Expand deck"
                })
                .tip(if deck_row.expanded {
                    "Collapse"
                } else {
                    "Expand"
                })
                .child(components::icon(
                    if deck_row.expanded {
                        &icons::DECK_CHEVRON_DOWN
                    } else {
                        &icons::DECK_CHEVRON_RIGHT
                    },
                    18.0,
                    colors.subtext,
                ))
                .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                    toggle_deck(state, path.clone(), tx)
                }),
        ));
    } else {
        name = name.child(el().w(CHEVRON_COLUMN));
    }
    name = name.child(components::icon_tile(
        theme::deck_hue(&deck_row.path, colors),
        if deck_row.has_children {
            &icons::DECK_LAYERS
        } else {
            &icons::DECK_BOOK
        },
    ));
    let label = row()
        .items_center()
        .gap_by(Space::GROUP)
        .min_w(0.0)
        .child(
            text(&deck_row.name)
                .font(theme::text_style(
                    15.0,
                    if depth == 0 { 600.0 } else { 500.0 },
                ))
                .color(colors.text)
                .truncate()
                .min_w(0.0)
                .help_when_truncated(deck_row.name.clone()),
        )
        .children(chip.map(|label| {
            chip_pill(format!("exam-chip-{}", deck_row.path), label, colors)
        }));
    let meta = || {
        text(&deck_row.meta)
            .font(theme::text_style(13.0, 400.0))
            .color(colors.subtext)
            .truncate()
            .min_w(0.0)
            .help_when_truncated(deck_row.meta.clone())
    };
    if depth == 0 || columns.compact {
        name.child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap_by(Space::INLINE)
                .child(label)
                .child(meta()),
        )
    } else {
        name.child(label.grow(1.0).min_w(0.0)).child(meta())
    }
}

fn chip_days(label: &str) -> String {
    label.split(" - ").next().unwrap_or(label).to_owned()
}

fn chip_pill(key: String, label: &str, colors: theme::Palette) -> El {
    row()
        .key(key)
        .shrink()
        .pad_x(Space::GROUP)
        .pad_y(Space::INLINE)
        .rounded(theme::Rounding::Chip)
        .fill(theme::alpha(colors.mauve, 0.18))
        .tip("Exam plan for this deck.")
        .child(
            text(label)
                .font(theme::text_style(11.0, 600.0))
                .color(colors.mauve),
        )
}
fn row_fill(
    deck_row: &DeckRow,
    colors: theme::Palette,
    selected: bool,
) -> rune::Color {
    let depth = deck_row.depth;
    let fill = if depth > 0 {
        colors.mantle
    } else if deck_row.has_children && deck_row.expanded {
        colors.surface0
    } else {
        colors.base
    };
    if selected {
        theme::blend(fill, colors.mauve, 0.35)
    } else {
        fill
    }
}
fn row_actions(
    menu_open: bool,
    style: Style,
    deck_row: &DeckRow,
    columns: Columns,
) -> El {
    let colors = style.colors;
    let mut actions = row()
        .w(columns.action)
        .items_center()
        .justify_end()
        .gap_by(Space::INLINE);
    if let Some(id) = deck_row.id {
        let is_open = menu_open;
        let key = format!("decks-menu-{id}-trigger");
        let shades = components::Shades {
            border: theme::alpha(colors.text, 0.0),
            fill: if is_open {
                theme::alpha(colors.mauve, 0.16)
            } else {
                theme::alpha(colors.text, 0.0)
            },
            ink: colors.subtext,
            hover: colors.surface0,
            press: theme::blend(colors.surface0, colors.surface1, 0.5),
            focus: colors.mauve,
        };
        actions = actions.child(components::pressable(
            shades,
            row()
                .key(key)
                .w(44.0)
                .shrink()
                .h(44.0)
                .items_center()
                .justify_center()
                .rounded(theme::Rounding::Control)
                .fill(shades.fill)
                .role("button")
                .label("Deck actions")
                .tip("Open deck actions")
                .child(
                    text("•••")
                        .font(theme::text_style(11.0, 400.0).tracking(2.0))
                        .color(colors.subtext),
                )
                .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                    let at = tx.press_point().map(|press| press.window());
                    open_menu(state, id, at, true);
                })
                .press_on_down(),
        ));
    }
    actions
}

#[derive(Clone, Copy)]
struct Columns {
    new: f32,
    learning: f32,
    review: f32,
    compact: bool,
    action: f32,
    max_indent: f32,
}

impl Columns {
    fn for_width(content: f32, compact: bool) -> Self {
        let mut columns = if compact {
            Self {
                new: 44.0,
                learning: 56.0,
                review: 52.0,
                compact: true,
                action: theme::MOBILE_TOUCH_TARGET,
                max_indent: 0.0,
            }
        } else {
            Self {
                new: theme::COUNT_COLUMN_WIDTH,
                learning: 88.0,
                review: theme::COUNT_COLUMN_WIDTH,
                compact: false,
                action: theme::ACTION_COLUMN_WIDTH,
                max_indent: 0.0,
            }
        };
        columns.max_indent = columns.indent_room(content);
        columns
    }

    fn indent_room(&self, content: f32) -> f32 {
        let counts = if self.compact {
            self.action
        } else {
            self.action + self.new + self.learning + self.review
        };
        let gaps = if self.compact {
            Space::GROUP.px()
        } else {
            4.0 * Space::GROUP.px()
        };
        let row = content
            - 2.0 * theme::BORDER_WIDTH
            - ROW_PAD_LEFT.px()
            - ROW_PAD_RIGHT.px()
            - counts
            - gaps;
        let name = if self.compact {
            COMPACT_NAME_MIN_WIDTH
        } else {
            NAME_MIN_WIDTH
        };
        (row - CHEVRON_COLUMN - DECK_TILE - 2.0 * Space::RELATED.px() - name)
            .max(0.0)
    }

    fn guide(&self, level: usize) -> f32 {
        self.indent(level) + CHEVRON_COLUMN * 0.5
    }

    fn indent(&self, depth: usize) -> f32 {
        let levels = f32::from(u16::try_from(depth).unwrap_or(u16::MAX));
        (INDENT_STEP * levels).min(self.max_indent)
    }
}

fn header_cell(label: &'static str, color: rune::Color, width: f32) -> El {
    row().w(width).justify_start().child(
        text(label)
            .font(theme::text_style(12.0, 600.0).tracking(0.72))
            .color(color),
    )
}
fn count_cell(
    value: usize,
    color: rune::Color,
    width: f32,
    review: bool,
    colors: theme::Palette,
) -> El {
    let weight = if value == 0 {
        600.0
    } else if review {
        700.0
    } else {
        600.0
    };
    let label = value.to_string();
    row().w(width).justify_start().child(
        text(label.clone())
            .font(theme::text_style(15.0, weight))
            .w(width)
            .color(if value == 0 { colors.overlay } else { color })
            .truncate()
            .help_when_truncated(label),
    )
}
fn pending(style: Style) -> El {
    let colors = style.colors;
    col()
        .key("decks-pending")
        .w_full()
        .min_h(260.0)
        .rounded(theme::Rounding::Panel)
        .fill(colors.base)
        .rim(colors.surface0)
}

fn empty(state: &AppState, style: Style) -> El {
    let (title, detail, label, glyph) = if state.decks.is_empty() {
        (
            "No decks yet",
            "Create a deck to start studying",
            "Create deck",
            &icons::PLUS_THIN,
        )
    } else {
        (
            "No decks match",
            "Try a different search",
            "Clear search",
            &icons::X,
        )
    };
    let action = if state.decks.is_empty() {
        toolbar_button(
            style,
            glyph,
            label,
            "decks-empty-action",
            |state: &mut AppState, _tx| {
                open_create(state);
            },
        )
    } else {
        components::button(style, Tone::Primary, glyph, label)
            .key("decks-empty-action")
            .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                state.decks_ui.search = TextEdit::new("");
                on_search_change(state);
            })
    };
    components::empty_state(
        style,
        "decks-empty",
        glyph,
        title,
        detail,
        Some(action.margin_t(Space::RELATED)),
    )
    .min_h(260.0)
}
