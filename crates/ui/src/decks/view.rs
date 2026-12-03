//! Deck table: visible rows, row rendering, and the empty state.

use std::{borrow::Cow, collections::HashSet};

use ranki_model::{Deck, DeckStats};
use rune::{
    El, GrowthSpec, PointerButton, PointerEvent, PointerPress, TextEdit, Tx,
    col, el, row, text,
};

use crate::{
    app::{RowHit, State as AppState, on_row},
    components::{self, ButtonTone},
    exam, icons,
    theme::{self, Style},
};

use super::{
    MenuState, State,
    actions::{open_create, study, toggle_deck},
    screen::toolbar_button,
    style::contains_lowercase,
    tree::{DeckRow, build_rows},
};

const ROW_HEIGHT_ESTIMATE: f32 = 60.0;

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
        let columns = Columns::for_width(compact);
        let mut header = row()
            .w_full()
            .min_h(48.0)
            .items_center()
            .pl(16.0)
            .pr(12.0)
            .gap(theme::SPACE_GROUP)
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
        let frame = 1.0;
        let mut table = col()
            .w_full()
            .radius(theme::PANEL_RADIUS - frame)
            .fill(colors.base)
            .clip_rounded(theme::PANEL_RADIUS - frame)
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
        // Every row is built again on each commit, so a table taller than the
        // window draws only the rows it shows.
        let eager_rows = f32::from(u16::try_from(count).unwrap_or(u16::MAX))
            * ROW_HEIGHT_ESTIMATE
            <= state.height;
        if eager_rows {
            let rows = self.rows.borrow();
            for row in rows.iter() {
                table.push_child(deck_row(state, style, row, columns));
            }
        } else {
            let rows =
                col()
                    .key("decks-rows")
                    .w_full()
                    .growth(GrowthSpec::default())
                    .virtual_rows(
                        count,
                        ROW_HEIGHT_ESTIMATE,
                        |state: &AppState, index| {
                            state.decks_ui.rows.borrow().get(index).map_or(
                                Cow::Borrowed("deck-row-missing"),
                                |row| {
                                    Cow::Owned(format!("deck-row-{}", row.path))
                                },
                            )
                        },
                        move |state: &AppState, index| {
                            let rows = state.decks_ui.rows.borrow();
                            rows.get(index).map_or(el(), |row| {
                                deck_row(state, style, row, columns)
                            })
                        },
                    )
                    .virtual_rows_version(self.revision.get());
            table.push_child(rows);
        }
        col()
            .key("decks-table")
            .w_full()
            .radius(theme::PANEL_RADIUS)
            .fill(colors.surface0)
            .padding(frame)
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
    let mut line = components::pressable(
        shades,
        row()
            .key(format!("deck-row-{}", deck_row.path))
            .w_full()
            .min_h(if depth == 0 { 68.0 } else { 56.0 })
            .items_center()
            .pt(1.0)
            .pl(16.0)
            .pr(12.0)
            .gap(theme::SPACE_GROUP)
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
    .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface0);
    if let Some(id) = row_id {
        line = line.data(RowHit(id));
    }
    if depth > 0 {
        line = line.child(
            el().pin(Some(34.0), Some(0.0), None, Some(0.0))
                .w(2.0)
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
            .child(count_cell(
                deck_row.stats.new_cards,
                colors.blue,
                columns.new,
                false,
                colors,
            ))
            .child(count_cell(
                deck_row.stats.learning_cards,
                colors.red,
                columns.learning,
                false,
                colors,
            ))
            .child(count_cell(
                deck_row.stats.review_cards,
                colors.green,
                columns.review,
                true,
                colors,
            ));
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
    let indent = if depth > 0 && !columns.compact {
        44.0 + 24.0
            * f32::from(
                u16::try_from(depth.saturating_sub(1)).unwrap_or(u16::MAX),
            )
    } else {
        0.0
    };
    let mut name = row()
        .items_center()
        .gap(theme::SPACE_RELATED)
        .pl(indent)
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
                .w(44.0)
                .h(44.0)
                .items_center()
                .justify_center()
                .radius(10.0)
                .fill(shades.fill)
                .role("button")
                .label(if deck_row.expanded {
                    "Collapse deck"
                } else {
                    "Expand deck"
                })
                .help(if deck_row.expanded {
                    "Click to collapse"
                } else {
                    "Click to expand"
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
                .on_press_tx(move |state: &mut AppState, _tx: &mut Tx| {
                    toggle_deck(state, path.clone())
                }),
        ));
    } else {
        name = name.child(el().w(44.0));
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
        .gap(theme::SPACE_GROUP)
        .min_w(0.0)
        .child(
            text(&deck_row.name)
                .font(theme::text_style(
                    15.0,
                    if depth == 0 { 600.0 } else { 500.0 },
                ))
                .color(colors.text)
                .truncate()
                .min_w(0.0),
        )
        .children(chip.map(|label| {
            chip_pill(format!("exam-chip-{}", deck_row.path), label, colors)
        }));
    // A grown line takes no height in the name column, which would leave the
    // column measured by the meta line alone and centered on it.
    let label = if depth == 0 { label } else { label.grow(1.0) };
    let meta = || {
        text(&deck_row.meta)
            .font(theme::text_style(13.0, 400.0))
            .color(colors.subtext)
            .truncate()
            .min_w(0.0)
    };
    if depth == 0 {
        let meta_line = row()
            .items_center()
            .gap(theme::SPACE_GROUP)
            .min_w(0.0)
            .child(meta());
        name.child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(label)
                .child(meta_line),
        )
    } else if deck_row.has_children {
        name.child(
            row()
                .items_center()
                .gap(theme::SPACE_GROUP)
                .min_w(0.0)
                .grow(1.0)
                .child(label.min_w(0.0))
                .child(meta()),
        )
    } else {
        name.child(label)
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
        .px(theme::SPACE_GROUP)
        .py(3.0)
        .radius(8.0)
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
        .gap(theme::SPACE_INLINE);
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
                .radius(10.0)
                .fill(shades.fill)
                .role("button")
                .label("Deck actions")
                .help("Click to manage deck")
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
}

impl Columns {
    fn for_width(compact: bool) -> Self {
        if compact {
            Self {
                new: 44.0,
                learning: 56.0,
                review: 52.0,
                compact: true,
                action: theme::ACTION_COLUMN_WIDTH,
            }
        } else {
            Self {
                new: theme::COUNT_COLUMN_WIDTH,
                learning: 88.0,
                review: theme::COUNT_COLUMN_WIDTH,
                compact: false,
                action: theme::ACTION_COLUMN_WIDTH,
            }
        }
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
        .radius(theme::PANEL_RADIUS)
        .fill(colors.base)
        .border(1.0, colors.surface0)
}

fn empty(state: &AppState, style: Style) -> El {
    let colors = style.colors;
    let (title, detail, label) = if state.decks.is_empty() {
        (
            "No decks yet",
            "Create a deck to start studying",
            "Create deck",
        )
    } else {
        ("No decks match", "Try a different search", "Clear search")
    };
    let action = if state.decks.is_empty() {
        toolbar_button(
            style,
            &icons::DECK_PLUS,
            label,
            "decks-empty-action",
            |state: &mut AppState, _tx| {
                open_create(state);
            },
        )
    } else {
        components::button(style, ButtonTone::Primary, label)
            .key("decks-empty-action")
            .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                state.decks_ui.search = TextEdit::new("");
                state.decks_ui.invalidate();
            })
    };
    col()
        .w_full()
        .min_h(260.0)
        .items_center()
        .justify_center()
        .gap(theme::SPACE_GROUP)
        .radius(theme::PANEL_RADIUS)
        .fill(colors.base)
        .border(1.0, colors.surface0)
        .child(
            text(title)
                .font(theme::text_style(24.0, 700.0))
                .color(colors.text),
        )
        .child(
            text(detail)
                .font(theme::text_style(14.0, 400.0))
                .color(colors.subtext),
        )
        .child(action.mt(theme::SPACE_RELATED))
}

#[cfg(test)]
mod tests {
    use ranki_model::DeckStats;
    use rune::{Cx, El, Env, Runtime, el, row};

    use crate::theme;

    use super::{Columns, chip_days, name_cell};
    use crate::decks::tree::{DeckRow, deck_meta};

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
            meta: "7 subdecks, 166 cards".to_owned(),
        };
        row()
            .w(344.0)
            .padding(16.0)
            .gap(8.0)
            .items_center()
            .child(name_cell(style, &deck, Columns::for_width(true), None))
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
            .find(|element| {
                element.text.as_deref() == Some("7 subdecks, 166 cards")
            })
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
            meta: "7 subdecks, 166 cards".to_owned(),
        };
        row().w(600.0).h(68.0).items_center().child(name_cell(
            style,
            &deck,
            Columns::for_width(false),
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
            .find(|element| {
                element.text.as_deref() == Some("7 subdecks, 166 cards")
            })
            .expect("meta text")
            .rect;
        let above = name[1];
        let below = 68.0 - (meta[1] + meta[3]);
        assert!(
            (above - below).abs() < 0.5,
            "name starts {above}pt down and its card count ends {below}pt up"
        );
    }

    #[test]
    fn deck_meta_separates_facts_with_a_comma() {
        assert_eq!(deck_meta(7, 166), "7 subdecks, 166 cards");
        assert_eq!(deck_meta(1, 1), "1 subdeck, 1 card");
        assert_eq!(deck_meta(0, 2), "2 cards");
    }

    #[test]
    fn the_chip_keeps_the_days_left_on_a_phone() {
        assert_eq!(chip_days("24d - 3 new/day"), "24d");
        assert_eq!(chip_days("24d - behind plan"), "24d");
        assert_eq!(chip_days("Exam today"), "Exam today");
    }
}
