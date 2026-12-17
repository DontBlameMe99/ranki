use crate::components::Tip;
use ranki_model::Id;
use std::{borrow::Cow, collections::HashSet, sync::Arc};

use crate::theme::Pad;
use crate::theme::Space;
use rune::{
    Color, El, GrowthSpec, PointerButton, PointerEvent, PointerPress, TextEdit,
    Tx, col, el, row, text,
};
use rune_kit as kit;

use crate::{
    app::{RowHit, State as AppState, TablePress, on_row},
    components::{self, BuildButton as _, BuildToolbarButton as _, Tone},
    exam, icons,
    theme::{self, Bordered, Style},
};

use super::{
    State,
    actions::{on_search_change, open_create, study, toggle_deck},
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

pub(super) struct ScreenLayout<'a> {
    pub(super) state: &'a AppState,
    pub(super) kit: kit::Kit,
    pub(super) style: Style,

    pub(super) width: f32,
    pub(super) content: f32,
}

impl<'a> ScreenLayout<'a> {
    pub(super) fn new(state: &'a AppState) -> Self {
        let style = Style::new(state.colors(), state.theme());
        let nav_width = state.nav.width(state);
        let width = theme::page_width(state.width, nav_width);
        let compact = theme::compact_content(state.width);
        let (px, _, _) = theme::page_padding(compact);
        let content = state.width
            - theme::visible_nav_width(state.width, nav_width)
            - px.times(2).px();
        Self {
            state,
            kit: state.kit(),
            style,

            width,
            content,
        }
    }
    pub(super) const fn compact(&self) -> bool {
        theme::compact_content(self.state.width)
    }
    pub(super) const fn mobile(&self) -> bool {
        theme::is_mobile_width(self.state.width)
    }
}

impl State {
    pub(super) fn sync_rows(&self, state: &AppState) {
        if !self.dirty.get() {
            return;
        }
        let query = state.decks_ui.search.text.trim().to_lowercase();
        let rows = self.visible_rows(state, &query);
        *self.offsets.borrow_mut() = Arc::from(components::fold::offsets(
            rows.iter().map(|row| (row.path.as_str(), true)),
            SUB_ROW_HEIGHT,
        ));
        *self.rows.borrow_mut() = rows;
        self.dirty.set(false);
    }

    fn visible_rows(
        &self,
        state: &AppState,
        query_lower: &str,
    ) -> Vec<DeckRow> {
        let decks = &state.decks;
        let deck_stats = &self.stats;
        let expanded = &state.expanded;
        if query_lower.is_empty() {
            return build_rows(decks, deck_stats, expanded);
        }
        let mut search_expanded = decks
            .iter()
            .map(|deck| deck.name.clone())
            .collect::<HashSet<_>>();
        for deck in decks {
            add_expanded_prefixes(&deck.name, &mut search_expanded);
        }
        let rows = build_rows(decks, deck_stats, &search_expanded);
        let mut keep = HashSet::new();
        for row in rows
            .iter()
            .filter(|row| row.path.to_lowercase().contains(query_lower))
        {
            let _ = keep.insert(row.path.as_str());
            insert_prefixes(&row.path, &mut keep);
        }
        rows.iter()
            .filter(|row| keep.contains(row.path.as_str()))
            .cloned()
            .collect()
    }

    pub(super) fn table(&self, page: &ScreenLayout<'_>) -> El {
        let state = page.state;
        let style = page.style;
        self.sync_rows(state);
        let count = self.rows.borrow().len();
        if count == 0 {
            return empty_table(state, style);
        }
        let columns = Columns::for_width(page.content, page.compact());
        let header = table_header(columns, style, page.compact());
        let mut table = col()
            .w_full()
            .rounded(theme::Rounding::Panel)
            .fill(style.colors.base)
            .clipped(theme::Rounding::Panel)
            .child(header)
            .on_any_press(
                move |_state: &mut AppState,
                      button: PointerButton,
                      press: PointerEvent,
                      tx: &mut Tx| {
                    on_row(
                        tx,
                        TablePress {
                            table: "decks-table",
                            button,
                            press,
                        },
                        open_row_menu,
                    );
                },
            );
        table = self.table_body(table, page);
        col()
            .key("decks-table")
            .w_full()
            .rounded(theme::Rounding::Panel)
            .fill(style.colors.surface0)
            .pad(Space::INLINE)
            .child(table)
    }

    fn table_body(&self, mut table: El, page: &ScreenLayout<'_>) -> El {
        let style = page.style;
        let columns = Columns::for_width(page.content, page.compact());
        let offsets = { self.offsets.borrow().clone() };
        let rows = VirtualRows {
            style,
            columns,
            offsets,
        };
        let list = col()
            .key("decks-rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                self.rows.borrow().len(),
                ROW_HEIGHT_ESTIMATE,
                row_key,
                move |state: &AppState, index| rows.row(state, index),
            )
            .virtual_overscan(0.5, 0.25)
            .virtual_rows_version(self.revision.get());
        let scrolled = if self.replaced.replace(false) {
            list.no_scroll_anchor()
        } else {
            list
        };
        table.push_child(scrolled);
        table
    }
}

fn add_expanded_prefixes(name: &str, expanded: &mut HashSet<String>) {
    expanded.extend(
        name.match_indices("::")
            .filter_map(|(index, _)| name.get(..index))
            .map(ToOwned::to_owned),
    );
}

fn insert_prefixes<'a>(name: &'a str, keep: &mut HashSet<&'a str>) {
    keep.extend(
        name.match_indices("::")
            .filter_map(|(index, _)| name.get(..index)),
    );
}

fn empty_table(state: &AppState, style: Style) -> El {
    if state.startup_load.pending() {
        pending(style)
    } else {
        empty(state, style)
    }
}

const fn open_row_menu(state: &mut AppState, id: Id, at: PointerPress) {
    state.open_menu(id, Some(at));
}

struct VirtualRows {
    style: Style,
    columns: Columns,
    offsets: Arc<[f32]>,
}

impl VirtualRows {
    fn row(&self, state: &AppState, index: usize) -> El {
        let rows = state.decks_ui.rows.borrow();
        let Some(row) = rows.get(index) else {
            return el();
        };
        let offset = self.offsets.get(index).copied().unwrap_or(0.0);
        DeckRowView {
            state,
            style: self.style,
            deck_row: row,
            columns: self.columns,
            fold_offset: offset,
            selected: false,
            chip: None,
            menu_open: false,
        }
        .build()
    }
}

fn row_key(state: &AppState, index: usize) -> Cow<'_, str> {
    let rows = state.decks_ui.rows.borrow();
    let Some(row) = rows.get(index) else {
        return Cow::Borrowed("deck-row-missing");
    };
    Cow::Owned(format!("deck-row-{}", row.path))
}

fn chip_for(label: String, width: f32) -> String {
    if theme::is_mobile_width(width) {
        chip_days(&label)
    } else {
        label
    }
}

fn study_row(state: &mut AppState, row_id: Option<Id>, tx: &mut Tx) {
    if let Some(id) = row_id {
        study(state, Some(id), tx);
    }
}

const fn open_row_secondary(
    state: &mut AppState,
    row_id: Option<Id>,
    press: PointerPress,
) {
    if let Some(id) = row_id {
        state.open_menu(id, Some(press));
    }
}

fn open_row_action_menu(state: &mut AppState, tx: &Tx, id: Id) {
    let at = tx.press_point().map(|press| press.window());
    state.open_lit_menu(id, at);
}

fn table_header(columns: Columns, style: Style, compact: bool) -> El {
    let colors = style.colors;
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
    header.child(el().w(columns.action))
}

/// Builds one deck row, reusing the subtree while every input it
/// reads is unchanged. The version carries the whole row, the column
/// widths, and the resolved selection, chip, and menu-lit values, so
/// a reused row's handlers (which capture only the deck id and the
/// chevron path, both in the version) cannot go stale.
struct DeckRowView<'a> {
    state: &'a AppState,
    style: Style,
    deck_row: &'a DeckRow,
    columns: Columns,
    fold_offset: f32,
    selected: bool,
    chip: Option<String>,
    menu_open: bool,
}

impl DeckRowView<'_> {
    fn build(mut self) -> El {
        let state = self.state;
        let style = self.style;
        let deck_row = self.deck_row;
        let columns = self.columns;
        let fold_offset = self.fold_offset;
        let selected =
            state.decks_ui.cursor.as_deref() == Some(deck_row.path.as_str());
        let chip = exam::chip_label(state, &deck_row.path)
            .map(|label| chip_for(label, state.width));
        let menu_open = deck_row.id.is_some_and(|id| {
            state.decks_ui.menu.is_some_and(|menu| menu.lit_for(id))
        });
        self.selected = selected;
        self.chip = chip;
        self.menu_open = menu_open;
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
                    deck_row.fold.has_children(),
                    deck_row.fold.is_expanded(),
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
                    self.chip.as_deref(),
                ),
            ),
            components::pointer::primary(),
        );
        rune::memo(format!("deck-row-memo-{}", deck_row.path), version, || {
            self.inner()
        })
    }

    fn inner(&self) -> El {
        let state = self.state;
        let style = self.style;
        let deck_row = self.deck_row;
        let columns = self.columns;
        let fold_offset = self.fold_offset;
        let row_id = deck_row.id;
        let colors = style.colors;
        let depth = deck_row.depth;
        let base_line = self.base_row();
        let tip_line = if row_id.is_some() {
            base_line.tip("Study this deck. Right-click for deck actions.")
        } else {
            base_line
        };
        let mut line =
            components::fold::row(tip_line, fold_offset, state.animations());
        if let Some(id) = row_id {
            line = line.data(RowHit(id));
        }
        line = self.with_guides(line, depth);
        if self.selected {
            line = line.child(
                el().pin(Some(0.0), Some(0.0), None, Some(0.0))
                    .w(3.0)
                    .fill(colors.mauve),
            );
        }
        line = line.child(self.name_cell(self.chip.as_deref()));
        if !columns.compact {
            line = line.children(self.count_cells());
        }
        line.child(self.row_actions(self.menu_open))
    }

    fn base_row(&self) -> El {
        let deck_row = self.deck_row;
        let colors = self.style.colors;
        let depth = deck_row.depth;
        let row_id = deck_row.id;
        let fill = row_fill(deck_row, colors, self.selected);
        let shades = components::Shades {
            border: theme::alpha(colors.text, 0.0),
            fill,
            ink: colors.text,
            hover: theme::blend(fill, colors.surface1, 0.5),
            press: theme::blend(fill, colors.surface1, 0.75),
            focus: colors.mauve,
        };
        components::pressable(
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
                    study_row(state, row_id, tx);
                })
                .on_secondary_press(
                    move |state: &mut AppState,
                          press: PointerPress,
                          _tx: &mut Tx| {
                        open_row_secondary(state, row_id, press);
                    },
                ),
        )
        .rim_on(theme::Edge::Top, colors.surface0)
    }

    fn with_guides(&self, mut line: El, depth: usize) -> El {
        let columns = self.columns;
        let colors = self.style.colors;
        let mut levels = (1..=depth)
            .map(|level| columns.guide(level))
            .collect::<Vec<_>>();
        levels.dedup();
        for x in levels {
            line = line.child(
                el().pin(Some(x), Some(0.0), None, Some(0.0))
                    .w(GUIDE_WIDTH)
                    .fill(colors.surface0),
            );
        }
        line
    }

    fn count_cells(&self) -> [El; 3] {
        [
            self.count_cell(DeckCount::New)
                .tip("New cards here and in its subdecks, not answered yet."),
            self.count_cell(DeckCount::Learning)
                .tip("Learning cards here and in its subdecks, back within minutes."),
            self.count_cell(DeckCount::Review)
                .tip("Review cards here and in its subdecks, back in days or months."),
        ]
    }

    fn count_cell(&self, kind: DeckCount) -> El {
        let colors = self.style.colors;
        let columns = self.columns;
        let stats = self.deck_row.stats;
        let (value, color, width, review) = match kind {
            DeckCount::New => {
                (stats.new_cards, colors.blue, columns.new, false)
            }
            DeckCount::Learning => {
                (stats.learning_cards, colors.red, columns.learning, false)
            }
            DeckCount::Review => {
                (stats.review_cards, colors.green, columns.review, true)
            }
        };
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

    fn name_cell(&self, chip: Option<&str>) -> El {
        let colors = self.style.colors;
        let deck_row = self.deck_row;
        let columns = self.columns;
        let depth = deck_row.depth;
        let name = row()
            .items_center()
            .gap_by(Space::RELATED)
            .pad_l(Space::nearest(columns.indent(depth)))
            .grow(1.0)
            .min_w(0.0)
            .child(self.chevron_cell(colors))
            .child(self.deck_tile(colors));
        let label = self.name_label(chip);
        let meta = self.meta_label(colors);
        if depth == 0 || columns.compact {
            name.child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap_by(Space::INLINE)
                    .child(label)
                    .child(meta),
            )
        } else {
            name.child(label.grow(1.0).min_w(0.0)).child(meta)
        }
    }

    fn chevron_cell(&self, colors: theme::Palette) -> El {
        let deck_row = self.deck_row;
        if !deck_row.fold.has_children() {
            return el().w(CHEVRON_COLUMN);
        }
        let expanded = deck_row.fold.is_expanded();
        let action_label = if expanded {
            "Collapse deck"
        } else {
            "Expand deck"
        };
        let action_tip = if expanded { "Collapse" } else { "Expand" };
        let chevron = if expanded {
            &icons::DECK_CHEVRON_DOWN
        } else {
            &icons::DECK_CHEVRON_RIGHT
        };
        let path = deck_row.path.clone();
        let shades = components::Shades {
            border: theme::alpha(colors.text, 0.0),
            fill: theme::alpha(colors.text, 0.0),
            ink: colors.subtext,
            hover: colors.surface0,
            press: theme::blend(colors.surface0, colors.surface1, 0.5),
            focus: colors.mauve,
        };
        components::pressable(
            shades,
            el().key(format!("decks-chevron-{}", deck_row.path))
                .w(CHEVRON_COLUMN)
                .h(44.0)
                .items_center()
                .justify_center()
                .rounded(theme::Rounding::Control)
                .fill(shades.fill)
                .role("button")
                .label(action_label)
                .tip(action_tip)
                .child(components::icon(chevron, 18.0, colors.subtext))
                .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                    toggle_deck(state, path.clone(), tx);
                }),
        )
    }

    fn deck_tile(&self, colors: theme::Palette) -> El {
        let deck_row = self.deck_row;
        let glyph = if deck_row.fold.has_children() {
            &icons::DECK_LAYERS
        } else {
            &icons::DECK_BOOK
        };
        components::icon_tile(theme::deck_hue(&deck_row.path, colors), glyph)
    }

    fn name_label(&self, chip: Option<&str>) -> El {
        let deck_row = self.deck_row;
        let colors = self.style.colors;
        let depth = deck_row.depth;
        row()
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
            }))
    }

    fn meta_label(&self, colors: theme::Palette) -> El {
        let meta = &self.deck_row.meta;
        text(meta)
            .font(theme::text_style(13.0, 400.0))
            .color(colors.subtext)
            .truncate()
            .min_w(0.0)
            .help_when_truncated(meta.clone())
    }

    fn row_actions(&self, menu_open: bool) -> El {
        let colors = self.style.colors;
        let columns = self.columns;
        let deck_row = self.deck_row;
        let fill = if menu_open {
            theme::alpha(colors.mauve, 0.16)
        } else {
            theme::alpha(colors.text, 0.0)
        };
        let mut actions = row()
            .w(columns.action)
            .items_center()
            .justify_end()
            .gap_by(Space::INLINE);
        if let Some(id) = deck_row.id {
            actions = actions.child(action_button(id, fill, colors));
        }
        actions
    }
}

fn action_button(id: Id, fill: Color, colors: theme::Palette) -> El {
    let key = format!("decks-menu-{id}-trigger");
    let shades = components::Shades {
        border: theme::alpha(colors.text, 0.0),
        fill,
        ink: colors.subtext,
        hover: colors.surface0,
        press: theme::blend(colors.surface0, colors.surface1, 0.5),
        focus: colors.mauve,
    };
    components::pressable(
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
                open_row_action_menu(state, tx, id);
            })
            .press_on_down(),
    )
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
    } else if deck_row.fold.has_children() && deck_row.fold.is_expanded() {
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
#[derive(Clone, Copy)]
enum DeckCount {
    New,
    Learning,
    Review,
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
        components::ToolbarButton::new(style, glyph, label).app(
            "decks-empty-action",
            |state: &mut AppState, _tx| {
                open_create(state);
            },
        )
    } else {
        components::Button::new(style, Tone::Primary, glyph)
            .app(label)
            .key("decks-empty-action")
            .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                state.decks_ui.search = TextEdit::new("");
                on_search_change(state);
            })
    };
    let mut empty = components::EmptyState::new(style, "decks-empty", glyph)
        .title(title)
        .detail(detail);
    empty = empty.action(action.margin_t(Space::RELATED));
    empty.build().min_h(260.0)
}
