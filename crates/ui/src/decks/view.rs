//! Deck table: visible rows, row rendering, and the empty state.

use crate::components::Tip;
use std::{borrow::Cow, collections::HashSet};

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
    MenuState, State,
    actions::{open_create, study, toggle_deck},
    style::contains_lowercase,
    tree::{DeckRow, build_rows},
};

const ROW_HEIGHT_ESTIMATE: f32 = 60.0;
/// Height of a deck at the top level, and of a subdeck under it.
const TOP_ROW_HEIGHT: f32 = 68.0;
const SUB_ROW_HEIGHT: f32 = 56.0;

/// How tall the row for a deck at this depth stands.
const fn row_height(depth: usize) -> f32 {
    if depth == 0 {
        TOP_ROW_HEIGHT
    } else {
        SUB_ROW_HEIGHT
    }
}
/// Horizontal padding inside a deck row.
const ROW_PAD_LEFT: Space = Space::BLOCK;
const ROW_PAD_RIGHT: Space = Space::RELATED;
/// Width of the chevron column. Every nested row keeps it, child or not, so
/// names at one depth line up.
const CHEVRON_COLUMN: f32 = 44.0;
/// Side of the deck's color tile, drawn on every row.
const DECK_TILE: f32 = 36.0;
/// Offset each level of nesting adds.
const INDENT_STEP: f32 = 16.0;
/// Width of the rule that marks one level of nesting.
const GUIDE_WIDTH: f32 = 2.0;
/// Room a deck name keeps, so a deep chain never squeezes it off the row.
/// A phone has less width to give, and takes the smaller figure.
const NAME_MIN_WIDTH: f32 = 96.0;
const COMPACT_NAME_MIN_WIDTH: f32 = 72.0;

impl State {
    fn sync_rows(&self, state: &AppState) {
        if !self.dirty.get() {
            return;
        }
        let query = state.decks_ui.search.text.trim().to_lowercase();
        let rows =
            visible_rows(&state.decks, &self.stats, &state.expanded, &query);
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
            // A read that is still in flight holds the panel open instead of
            // offering to create the first deck.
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
                        .absolute(60.0, 16.5),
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
                            state.decks_ui.menu = Some(MenuState {
                                id,
                                at: Some(at),
                                lit: false,
                            });
                        },
                    );
                },
            );
        // Rows sit in a growth stack keyed by deck path, the shape the browse
        // table uses, so a deck folds its subdecks shut instead of dropping
        // them on the row below. The stack draws only the rows it shows.
        let offsets = {
            let rows = self.rows.borrow();
            components::fold::offsets(
                rows.iter().map(|row| (row.path.as_str(), true)),
                SUB_ROW_HEIGHT,
            )
        };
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
        if contains_lowercase(&row.path, query_lower) {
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

fn deck_row(
    state: &AppState,
    style: Style,
    deck_row: &DeckRow,
    columns: Columns,
    exit_offset: f32,
) -> El {
    let colors = style.colors;
    let depth = deck_row.depth;
    let row_id = deck_row.id;
    let fill = row_fill(deck_row, colors);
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
                        state.decks_ui.menu = Some(MenuState {
                            id,
                            at: Some(press),
                            lit: false,
                        });
                    }
                },
            ),
    )
    .rim_on(theme::Edge::Top, colors.surface0);
    let mut line = components::fold::row(line, exit_offset, state.animations());
    if let Some(id) = row_id {
        line = line.data(RowHit(id));
    }
    // A rule per level from this row's own up, so the level a deck hangs
    // from keeps its column marked. Levels past the room share an offset, so
    // equal positions draw one rule.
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
    let chip = exam::chip_label(state, &deck_row.path);
    let chip = chip.map(|label| {
        if theme::is_mobile_width(state.width) {
            chip_days(&label)
        } else {
            label
        }
    });
    line = line.child(name_cell(style, deck_row, columns, chip.as_deref()));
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
    line.child(row_actions(state.decks_ui.menu, style, deck_row, columns))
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
        // A deck with nothing to fold keeps the chevron's room, so its name
        // starts where a parent's does.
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
    // The exam chip rides with the name so the date reads as part of the
    // title.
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
    // A grown line takes no height in a column, so the stacked lines stay
    // ungrown and only a line that shares the row with a count grows.
    let meta = || {
        text(&deck_row.meta)
            .font(theme::text_style(13.0, 400.0))
            .color(colors.subtext)
            .truncate()
            .min_w(0.0)
            .help_when_truncated(deck_row.meta.clone())
    };
    // A phone has no room for a card count beside the name, and a deck at the
    // top level stacks it under the name, so the name keeps the width.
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

/// The chip at phone width: the days left, without the pace detail, so the
/// deck name keeps room on its line.
fn chip_days(label: &str) -> String {
    label.split(" - ").next().unwrap_or(label).to_owned()
}

/// The exam chip a deck row shows.
fn chip_pill(key: String, label: &str, colors: theme::Palette) -> El {
    row()
        .key(key)
        .shrink()
        .pad_x(Space::GROUP)
        .pad_y(Space::INLINE)
        .rounded(theme::Rounding::Chip)
        .fill(theme::alpha(colors.mauve, 0.18))
        .child(
            text(label)
                .font(theme::text_style(11.0, 600.0))
                .color(colors.mauve),
        )
}

fn row_fill(deck_row: &DeckRow, colors: theme::Palette) -> rune::Color {
    let depth = deck_row.depth;
    if depth > 0 {
        colors.mantle
    } else if deck_row.has_children && deck_row.expanded {
        colors.surface0
    } else {
        colors.base
    }
}

fn row_actions(
    menu: Option<MenuState>,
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
        let is_open = menu.is_some_and(|menu| menu.lit && menu.id == id);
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
                .tip("Manage deck")
                .child(
                    text("•••")
                        .font(theme::text_style(11.0, 400.0).tracking(2.0))
                        .color(colors.subtext),
                )
                .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                    let at = tx.press_point().map(|press| press.window());
                    state.decks_ui.menu = Some(MenuState { id, at, lit: true });
                }),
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
    /// Furthest a nested name moves right before the name loses its room.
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

    /// How far the indent can reach in this row width, once the chevron and a
    /// readable name have their room. A chain deeper than this shares the last
    /// offset instead of pushing the name out of the row.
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

    /// X of the rule that marks where one level of nesting starts: the left
    /// of that level's chevron slot. A pin is placed from the row's padding
    /// box, so this is 16 points left of the chevron's own middle.
    fn guide(&self, level: usize) -> f32 {
        self.indent(level) + CHEVRON_COLUMN * 0.5
    }

    /// Where a row's chevron column starts, so each level of nesting sits one
    /// step right of the level above it.
    fn indent(&self, depth: usize) -> f32 {
        let levels = f32::from(u16::try_from(depth).unwrap_or(u16::MAX));
        (INDENT_STEP * levels).min(self.max_indent)
    }
}

fn header_cell(label: &'static str, color: rune::Color, width: f32) -> El {
    row().w(width).justify_center().child(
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
    row().w(width).justify_center().child(
        text(value.to_string())
            .font(theme::text_style(15.0, weight))
            .color(if value == 0 { colors.overlay } else { color }),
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
            &icons::DECK_PLUS,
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
                state.decks_ui.replace();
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

#[cfg(test)]
mod tests {
    use ranki_model::DeckStats;
    use rune::{Cx, El, Env, Runtime, col, el, row};

    use crate::theme;

    use super::{Columns, INDENT_STEP, chip_days, name_cell};
    use crate::decks::tree::{DeckRow, deck_meta};
    use crate::theme::Pad;
    use crate::theme::Space;

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "Rune view functions take the state by reference"
    )]
    fn row_view(_: &(), _cx: &mut Cx<()>) -> El {
        let style = theme::Style::new(theme::mocha(), theme::Theme::Dark);
        let deck = DeckRow {
            id: None,
            path: "rbbk".to_owned(),
            name: "rbbk".to_owned(),
            depth: 0,
            stats: DeckStats {
                new_cards: 7,
                learning_cards: 0,
                review_cards: 166,
                total_cards: 173,
            },
            has_children: true,
            expanded: true,
            meta: "166 cards".to_owned(),
        };
        row()
            .w(344.0)
            .pad(Space::BLOCK)
            .gap_by(Space::GROUP)
            .items_center()
            .child(name_cell(
                style,
                &deck,
                Columns::for_width(344.0, true),
                None,
            ))
            .child(el().key("actions").w(theme::ACTION_COLUMN_WIDTH).h(44.0))
    }

    #[test]
    fn parent_meta_stops_before_the_actions_column() {
        let mut rt =
            Runtime::new((), row_view, (390.0, 844.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let meta = rt
            .elements()
            .into_iter()
            .find(|element| element.text.as_deref() == Some("166 cards"))
            .expect("meta text");
        let actions = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("actions"))
            .expect("actions");
        assert!(meta.truncate);
        assert!(meta.rect[0] + meta.rect[2] <= actions.rect[0]);
    }

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "Rune view functions take the state by reference"
    )]
    fn root_row_view(_: &(), _cx: &mut Cx<()>) -> El {
        let style = theme::Style::new(theme::mocha(), theme::Theme::Dark);
        let deck = DeckRow {
            id: None,
            path: "rbbk".to_owned(),
            name: "rbbk".to_owned(),
            depth: 0,
            stats: DeckStats {
                new_cards: 0,
                learning_cards: 0,
                review_cards: 1,
                total_cards: 166,
            },
            has_children: true,
            expanded: true,
            meta: "166 cards".to_owned(),
        };
        row().w(600.0).h(68.0).items_center().child(name_cell(
            style,
            &deck,
            Columns::for_width(600.0, false),
            None,
        ))
    }

    #[test]
    fn parent_name_and_card_count_center_in_the_row() {
        let mut rt =
            Runtime::new((), root_row_view, (600.0, 68.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let texts = rt.elements();
        let name = texts
            .iter()
            .find(|element| element.text.as_deref() == Some("rbbk"))
            .expect("name text")
            .rect;
        let meta = texts
            .iter()
            .find(|element| element.text.as_deref() == Some("166 cards"))
            .expect("meta text")
            .rect;
        let above = name[1];
        let below = 68.0 - (meta[1] + meta[3]);
        assert!(
            (above - below).abs() < 0.5,
            "name starts {above}pt down and its card count ends {below}pt up"
        );
    }

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "Rune view functions take the state by reference"
    )]
    fn leaf_row_view(_: &(), _cx: &mut Cx<()>) -> El {
        let style = theme::Style::new(theme::mocha(), theme::Theme::Dark);
        let deck = deck_at("Parent::Child", 1, false);
        row().w(600.0).h(56.0).items_center().child(name_cell(
            style,
            &deck,
            Columns::for_width(600.0, false),
            None,
        ))
    }

    #[test]
    fn a_leaf_subdeck_draws_its_card_count_on_the_name_line() {
        let mut rt =
            Runtime::new((), leaf_row_view, (600.0, 56.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let texts = rt.elements();
        let name = texts
            .iter()
            .find(|element| element.text.as_deref() == Some("Child"))
            .expect("name text")
            .rect;
        let meta = texts
            .iter()
            .find(|element| element.text.as_deref() == Some("0 cards"))
            .expect("meta text")
            .rect;
        assert!(
            meta[0] >= name[0] + name[2],
            "the count overlaps the name, {:.1}pt into its {}pt width",
            meta[0] - name[0],
            name[2]
        );
        let name_middle = name[1] + name[3] * 0.5;
        let meta_middle = meta[1] + meta[3] * 0.5;
        assert!(
            (meta_middle - name_middle).abs() < 0.5,
            "the count centers {}pt off the name's line",
            meta_middle - name_middle
        );
    }

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "Rune view functions take the state by reference"
    )]
    fn compact_row_view(_: &(), _cx: &mut Cx<()>) -> El {
        let style = theme::Style::new(theme::mocha(), theme::Theme::Dark);
        let deck = deck_at("Parent::Child", 1, true);
        row().w(358.0).h(56.0).items_center().child(name_cell(
            style,
            &deck,
            Columns::for_width(358.0, true),
            None,
        ))
    }

    #[test]
    fn a_phone_row_centers_its_name_and_count() {
        let mut rt = Runtime::new(
            (),
            compact_row_view,
            (390.0, 56.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        let texts = rt.elements();
        let name = texts
            .iter()
            .find(|element| element.text.as_deref() == Some("Child"))
            .expect("name text")
            .rect;
        let meta = texts
            .iter()
            .find(|element| element.text.as_deref() == Some("0 cards"))
            .expect("meta text")
            .rect;
        let above = name[1];
        let below = 56.0 - (meta[1] + meta[3]);
        assert!(
            (above - below).abs() < 0.5,
            "name starts {above}pt down, its count ends {below}pt up"
        );
    }

    #[test]
    fn deck_meta_names_the_cards() {
        assert_eq!(deck_meta(166), "166 cards");
        assert_eq!(deck_meta(1), "1 card");
        assert_eq!(deck_meta(0), "0 cards");
    }

    fn deck_at(path: &str, depth: usize, has_children: bool) -> DeckRow {
        DeckRow {
            id: None,
            path: path.to_owned(),
            name: path.rsplit("::").next().unwrap_or(path).to_owned(),
            depth,
            stats: DeckStats::default(),
            has_children,
            expanded: false,
            meta: String::from("0 cards"),
        }
    }

    /// Five rows of one chain, laid out at the width a table really gets.
    fn nested_rows(content: f32, compact: bool) -> El {
        let style = theme::Style::new(theme::mocha(), theme::Theme::Dark);
        let columns = Columns::for_width(content, compact);
        let rows = [
            deck_at("Root", 0, true),
            deck_at("Root::One", 1, true),
            deck_at("Root::Sibling", 1, false),
            deck_at("Root::One::Two", 2, true),
            deck_at("Root::One::Two::Three", 3, false),
        ];
        col().w(content).children(rows.iter().map(|deck| {
            row()
                .w_full()
                .h(56.0)
                .items_center()
                .child(name_cell(style, deck, columns, None))
        }))
    }

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "Rune view functions take the state by reference"
    )]
    fn nested_rows_view(_: &(), _cx: &mut Cx<()>) -> El {
        nested_rows(900.0, false)
    }

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "Rune view functions take the state by reference"
    )]
    fn compact_rows_view(_: &(), _cx: &mut Cx<()>) -> El {
        nested_rows(696.0, true)
    }

    /// Every level one step right of the level above it.
    fn assert_levels_step_right(rt: &Runtime<()>) {
        let x = |name: &str| {
            rt.elements()
                .into_iter()
                .find(|element| element.text.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("no name {name:?}"))
                .rect[0]
        };
        let root = x("Root");
        let one = x("One");
        let sibling = x("Sibling");
        let two = x("Two");
        let three = x("Three");
        assert!(
            (one - root - INDENT_STEP).abs() < 0.5,
            "level one starts {} past the root name",
            one - root
        );
        assert!(
            (sibling - one).abs() < 0.5,
            "a leaf sits at {sibling}, a parent at its depth at {one}"
        );
        assert!(
            (two - one - INDENT_STEP).abs() < 0.5,
            "level two moves {} past level one",
            two - one
        );
        assert!(
            (three - two - INDENT_STEP).abs() < 0.5,
            "a leaf at level three moves {} past level two",
            three - two
        );
    }

    #[test]
    fn each_level_moves_right_and_a_leaf_keeps_its_parents_column() {
        let mut rt = Runtime::new(
            (),
            nested_rows_view,
            (900.0, 280.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert_levels_step_right(&rt);
    }

    #[test]
    fn each_level_moves_right_at_a_compact_width() {
        let mut rt = Runtime::new(
            (),
            compact_rows_view,
            (960.0, 280.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert_levels_step_right(&rt);
    }

    #[test]
    fn every_level_gets_a_rule_right_of_the_one_above() {
        let columns = Columns::for_width(984.0, false);
        let rules = (1..=6)
            .map(|level| columns.guide(level))
            .collect::<Vec<_>>();
        assert!(
            rules.windows(2).all(|pair| pair[1] - pair[0] > 0.5),
            "the rules march right: {rules:?}"
        );
    }

    #[test]
    fn a_deep_chain_stops_indenting_at_the_room_the_name_needs() {
        // 358 is the table's width in a 390 point window.
        let columns = Columns::for_width(358.0, true);
        assert!(columns.max_indent >= INDENT_STEP, "a phone indents once");
        let wanted = 20.0 * INDENT_STEP;
        let deepest = columns.indent(20);
        assert!(
            deepest < wanted,
            "a twenty-deep chain indented {deepest} of the {wanted} it wanted"
        );
        assert_eq!(
            deepest, columns.max_indent,
            "every level past the room shares the last offset"
        );
    }

    #[test]
    fn the_chip_keeps_the_days_left_on_a_phone() {
        assert_eq!(chip_days("24d - 3 new/day"), "24d");
        assert_eq!(chip_days("24d - behind plan"), "24d");
        assert_eq!(chip_days("Exam today"), "Exam today");
    }
}
