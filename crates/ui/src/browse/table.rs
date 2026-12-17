use crate::components::Tip;
use crate::theme::Pad;
use crate::theme::Space;
use ranki_model::Id;
use rune::{Align, Color, El, Span, TextStyle, Tx, el, rich, row, text};

use super::{
    BrowseSort,
    actions::{
        long_press_card, open_card_menu, press_point, set_sort, tap_card,
        toggle_group,
    },
    data::{BrowseEntry, BrowseGroup, BrowserRow, LEECH_TAG},
    metrics::{
        BUTTON_SIZE, CARD_INDENT, Columns, HEADER_ROW_HEIGHT, MARKER_WIDTH,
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
    components::{self, BuildButton as _, Tone},
    icons,
    theme::{self, Bordered, Style},
};

const QUESTION_LINE_HEIGHT: f32 = 19.6;
const SELECTED_DARK: &str = "#241f33";
const OPEN_SUB_DARK: &str = "#262637";
const SELECTED_LIGHT_MIX: f32 = 0.14;

#[derive(Clone, Copy, PartialEq, Eq)]
enum HeaderColumn {
    Name,
    Cards,
    Due,
    Interval,
    Reps,
}

impl HeaderColumn {
    const fn key(self) -> &'static str {
        match self {
            Self::Name => "browse-name-header",
            Self::Cards => "browse-cards-header",
            Self::Due => "browse-due-header",
            Self::Interval => "browse-interval-header",
            Self::Reps => "browse-reps-header",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Name => "NAME",
            Self::Cards => "CARDS",
            Self::Due => "DUE",
            Self::Interval => "INTERVAL",
            Self::Reps => "REPS",
        }
    }

    const fn sort(self) -> Option<BrowseSort> {
        match self {
            Self::Name => Some(BrowseSort::Field),
            Self::Cards => None,
            Self::Due => Some(BrowseSort::Due),
            Self::Interval => Some(BrowseSort::Interval),
            Self::Reps => Some(BrowseSort::Reps),
        }
    }

    const fn width(self, columns: Columns) -> Option<f32> {
        match self {
            Self::Name => None,
            Self::Cards => Some(columns.cards),
            Self::Due => Some(columns.due),
            Self::Interval => Some(columns.interval),
            Self::Reps => Some(columns.reps),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct HeaderStyle {
    pub(super) colors: theme::Palette,
    pub(super) active: BrowseSort,
    pub(super) descending: bool,
}

const fn sort_tip(sort: BrowseSort) -> &'static str {
    match sort {
        BrowseSort::Field => "Sort by name. Press again to reverse the order.",
        BrowseSort::Due => {
            "Sort by due date. Press again to reverse the order."
        }
        BrowseSort::Interval => {
            "Sort by interval. Press again to reverse the order."
        }
        BrowseSort::Reps => {
            "Sort by repetitions, meaning how many times a card was answered. \
             Press again to reverse the order."
        }
    }
}

fn header_cell(
    column: HeaderColumn,
    columns: Columns,
    style: HeaderStyle,
) -> El {
    let label = column.label();
    let shown = match column.sort() {
        Some(sort) if style.active == sort => {
            if style.descending {
                format!("{label} v")
            } else {
                format!("{label} ^")
            }
        }
        _ => label.to_owned(),
    };
    let element = text(shown.clone())
        .key(column.key())
        .font(theme::text_style(12.0, 600.0).tracking(0.72))
        .color(style.colors.subtext)
        .truncate()
        .help_when_truncated(shown);
    let sized = match column.width(columns) {
        Some(column_width) => element.w(column_width).align(Align::Start),
        None => element.grow(1.0).min_w(0.0),
    };
    let Some(sort) = column.sort() else {
        return sized;
    };
    sized
        .cursor(rune::Cursor::Pointer)
        .tip(sort_tip(sort))
        .on_press_tx(move |state: &mut AppState, _tx: &mut Tx| {
            set_sort(state, sort);
        })
}

pub(super) fn header_row(
    columns: Columns,
    style: HeaderStyle,
    sticky: bool,
) -> El {
    let colors = style.colors;
    let wide = columns.is_wide();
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
            header_cell(HeaderColumn::Name, columns, style).pad_l(name_leading),
        );
    if sticky {
        header = header.sticky_top(0.0);
    }
    if wide {
        header = header.child(header_cell(HeaderColumn::Cards, columns, style));
    }
    header = header.child(header_cell(HeaderColumn::Due, columns, style));
    if wide {
        header = header
            .child(header_cell(HeaderColumn::Interval, columns, style))
            .child(header_cell(HeaderColumn::Reps, columns, style));
    }
    header.child(el().key("browse-actions-header").w(columns.actions))
}

fn marker(x: f32, colors: theme::Palette) -> El {
    el().absolute(x, 0.0)
        .w(MARKER_WIDTH)
        .h_full()
        .fill(colors.surface0)
        .a11y_hidden()
}

fn steps(depth: usize) -> f32 {
    f32::from(u16::try_from(depth).unwrap_or(u16::MAX))
}

fn group_indent(depth: usize) -> f32 {
    SUB_STEP * steps(depth)
}

fn card_indent(wide: bool, depth: usize) -> f32 {
    let base = if wide {
        CARD_INDENT.px()
    } else {
        MOBILE_CARD_INDENT.px()
    };
    base + SUB_STEP * steps(depth)
}

fn rule_x(level: usize) -> f32 {
    ROW_PAD_LEFT.px() + group_indent(level) + BUTTON_SIZE * 0.5
}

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
    if sub && !group.state.is_expanded() {
        return colors.mantle;
    }
    if sub {
        if colors.base.r < 0.5 {
            return theme::parse_hex_color(OPEN_SUB_DARK)
                .unwrap_or(colors.mantle);
        }
        return theme::blend(colors.base, colors.mauve, 0.10);
    }
    if group.state.is_expanded() {
        colors.surface0
    } else {
        Color::TRANSPARENT
    }
}

fn row_hover_fill(fill: Color, colors: theme::Palette) -> Color {
    let rest = if fill.a > 0.0 { fill } else { colors.base };
    theme::blend(rest, colors.surface1, 0.5)
}

pub(super) struct CardRef<'a> {
    pub(super) id: Id,
    pub(super) row: &'a BrowserRow,
}

pub(super) struct RowView<'a> {
    pub(super) state: &'a AppState,
    pub(super) columns: Columns,
    pub(super) colors: theme::Palette,
    pub(super) fold_offset: f32,
    pub(super) animations: bool,
}

impl RowView<'_> {
    fn deck_action(&self, deck_id: Option<Id>, lit: bool) -> El {
        let width = self.columns.actions;
        let colors = self.colors;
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
                    state.open_lit_deck_menu(id, at);
                })
                .press_on_down()
                .child(components::icon(&MORE, TILE_ICON_SIZE, colors.subtext)),
        ))
    }

    pub(super) fn group(&self, group: &BrowseGroup) -> El {
        let columns = self.columns;
        let colors = self.colors;
        let fold_offset = self.fold_offset;
        let animations = self.animations;
        let deck_id = group.deck_id;
        let menu_lit = deck_id.is_some_and(|id| {
            self.state
                .decks_ui
                .menu
                .is_some_and(|menu| menu.lit_for(id))
        });
        let wide = columns.is_wide();
        let path = group.path.clone();
        let depth = group.path.matches("::").count();
        let mut line = row()
            .key(format!("browse-group-{path}"))
            .min_h(ROW_MIN_HEIGHT)
            .w_full()
            .pad_l(ROW_PAD_LEFT)
            .pad_r(ROW_PAD_RIGHT)
            .gap_by(ROW_GAP)
            .items_center()
            .fill(group_fill(group, depth > 0, colors))
            .hover_fill(row_hover_fill(
                group_fill(group, depth > 0, colors),
                colors,
            ))
            .rim_on(theme::Edge::Top, colors.surface0)
            .focus_ring(2.0, 2.0, colors.mauve)
            .cursor(rune::Cursor::Pointer)
            .role("button")
            .label(format!("Toggle deck {path}"))
            .on_press_tx(move |state: &mut AppState, tx| {
                toggle_group(state, &path, tx);
            })
            .child(self.group_first(group, depth));
        line =
            line.on_secondary_press(move |state: &mut AppState, press, _tx| {
                open_group_secondary(state, deck_id, press);
            });
        if let Some(id) = deck_id {
            line = line.data(DeckRowHit(id));
        }
        if wide {
            line = line.child(group_count_cell(group, columns.cards, colors));
        }
        line = line
            .child(el().w(columns.due))
            .child(el().w(columns.interval))
            .child(el().w(columns.reps))
            .child(self.deck_action(deck_id, menu_lit));
        for level in 0..depth {
            line = line.child(marker(rule_x(level), colors));
        }
        components::fold::row(line, fold_offset, animations)
    }

    fn group_first(&self, group: &BrowseGroup, depth: usize) -> El {
        let columns = self.columns;
        let colors = self.colors;
        let wide = columns.is_wide();
        let sub = depth > 0;
        let glyph = if group.state.has_children() {
            &DECK_LAYERS
        } else {
            &DECK_BOOK
        };
        let mut first = row()
            .grow(1.0)
            .min_w(0.0)
            .gap_by(Space::nearest(if wide {
                NAME_GAP.px()
            } else {
                ROW_GAP.px()
            }))
            .items_center()
            .child(self.group_chevron(group))
            .child(deck_tile(
                glyph,
                sub || !wide,
                theme::deck_hue(&group.path, colors),
            ))
            .child(self.group_title(group, sub));
        if depth > 0 {
            first = first.pad_l(Space::nearest(group_indent(depth)));
        }
        first
    }

    fn group_chevron(&self, group: &BrowseGroup) -> El {
        let colors = self.colors;
        let expanded = group.state.is_expanded();
        let action = if expanded { "Collapse" } else { "Expand" };
        let icon = if expanded {
            &DECK_CHEVRON_DOWN
        } else {
            &DECK_CHEVRON_RIGHT
        };
        let path = group.path.clone();
        let shades = components::Shades {
            border: theme::alpha(colors.text, 0.0),
            fill: Color::TRANSPARENT,
            ink: colors.subtext,
            hover: colors.surface0,
            press: Color::TRANSPARENT,
            focus: colors.mauve,
        };
        components::pressable(
            shades,
            row()
                .size(BUTTON_SIZE, BUTTON_SIZE)
                .items_center()
                .justify_center()
                .rounded(theme::Rounding::Control)
                .fill(Color::TRANSPARENT)
                .role("button")
                .label(format!("{action} deck {}", group.path))
                .tip(format!("{action} deck {}", group.path))
                .on_press_tx(move |state: &mut AppState, tx| {
                    toggle_group(state, &path, tx);
                })
                .child(components::icon(icon, TILE_ICON_SIZE, colors.subtext)),
        )
    }

    fn group_title(&self, group: &BrowseGroup, sub: bool) -> El {
        let colors = self.colors;
        text(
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
        .min_w(24.0)
    }

    pub(super) fn card(&self, card: &CardRef<'_>) -> El {
        let id = card.id;
        let row_data = card.row;
        let active = self.state.browse.selection.contains(&id);
        let columns = self.columns;
        let colors = self.colors;
        let fold_offset = self.fold_offset;
        let animations = self.animations;
        let wide = columns.is_wide();
        let depth = row_data.deck.matches("::").count();
        let pad_left = ROW_PAD_LEFT.px() + card_indent(wide, depth);
        let fill = card_fill(active, colors);
        let label = card_label(row_data);
        let menu_shades = card_menu_shades(colors);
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
                card_secondary(state, id, press);
            })
            .on_double_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                state.card_double_click(id, tx);
            })
            .data(RowHit(id))
            .child(question_element(id, row_data, colors));
        if wide {
            line = line.child(el().w(columns.cards));
        }
        if row_data.is_leech() {
            line = line.child(leech_badge(id, colors));
        }
        line = line.child(due_cell(&DueCell {
            id,
            row: row_data,
            active,
            columns,
            colors,
        }));
        if wide {
            line = line.children(self.detail_cells(row_data, id));
        }
        line = line.child(self.card_action(id, menu_shades));
        let rules =
            (0..rule_count(depth)).map(|level| marker(rule_x(level), colors));
        components::fold::row(line.children(rules), fold_offset, animations)
    }

    fn detail_cells(&self, row_data: &BrowserRow, id: Id) -> [El; 2] {
        let columns = self.columns;
        let colors = self.colors;
        let interval = if row_data.interval > 0 {
            theme::interval_label(row_data.interval)
        } else {
            String::from("-")
        };
        let reps = row_data.reps.to_string();
        [
            text(interval.clone())
                .key(format!("browse-interval-{id}"))
                .font(theme::text_style(13.0, 600.0))
                .color(colors.text)
                .w(columns.interval)
                .align(Align::Start)
                .truncate()
                .help_when_truncated(interval),
            text(reps.clone())
                .key(format!("browse-reps-{id}"))
                .font(theme::text_style(13.0, 600.0))
                .color(colors.text)
                .w(columns.reps)
                .align(Align::Start)
                .truncate()
                .help_when_truncated(reps),
        ]
    }

    fn card_action(&self, id: Id, shades: components::Shades) -> El {
        let columns = self.columns;
        let colors = self.colors;
        row().w(columns.actions).child(components::pressable(
            shades,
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
                    open_card_action(state, id, tx);
                })
                .press_on_down()
                .child(components::icon(&MORE, TILE_ICON_SIZE, colors.subtext)),
        ))
    }

    pub(super) fn entry(&self, entry: &BrowseEntry) -> El {
        match entry {
            BrowseEntry::Group(group) => self.group(group),
            BrowseEntry::Card { row } => self.card_entry(*row),
        }
    }

    fn card_entry(&self, index: usize) -> El {
        let Some(id) = self.state.browse.hits.get(index).map(|hit| hit.card_id)
        else {
            return el();
        };
        let Some(row) = self.state.browse.rows.get(&id) else {
            return el().h(ROW_MIN_HEIGHT).w_full();
        };
        self.card(&CardRef { id, row })
    }
}

fn open_group_secondary(
    state: &mut AppState,
    deck_id: Option<Id>,
    press: rune::PointerPress,
) {
    if let Some(id) = deck_id {
        state.open_deck_menu(id, Some(press));
    }
}

fn group_count_cell(
    group: &BrowseGroup,
    width: f32,
    colors: theme::Palette,
) -> El {
    let label = format!("{} cards", group.count);
    text(label.clone())
        .font(theme::TEXT_CAPTION)
        .color(colors.subtext)
        .w(width)
        .align(Align::Start)
        .truncate()
        .help_when_truncated(label)
}

fn leech_badge(id: Id, colors: theme::Palette) -> El {
    components::keycap_tinted(colors.peach, LEECH_TAG)
        .key(format!("browse-leech-{id}"))
        .a11y_hidden()
        .tip("A card you keep forgetting, tagged leech.")
}

#[derive(Clone, Copy)]
struct DueCell<'a> {
    id: Id,
    row: &'a BrowserRow,
    active: bool,
    columns: Columns,
    colors: theme::Palette,
}

fn due_cell(spec: &DueCell<'_>) -> El {
    let DueCell {
        id,
        row,
        active,
        columns,
        colors,
    } = *spec;
    text(row.due.clone())
        .key(format!("browse-due-{id}"))
        .font(theme::text_style(13.0, 600.0))
        .color(if active { colors.mauve } else { colors.text })
        .w(columns.due)
        .align(Align::Start)
        .truncate()
        .help_when_truncated(row.due.clone())
}

fn card_fill(active: bool, colors: theme::Palette) -> Color {
    if active {
        selected_fill(colors)
    } else {
        colors.crust
    }
}

fn card_label(row_data: &BrowserRow) -> String {
    if row_data.is_leech() {
        format!("Select card {}, leech", row_data.question)
    } else {
        format!("Select card {}", row_data.question)
    }
}

fn card_menu_shades(colors: theme::Palette) -> components::Shades {
    components::Shades {
        border: theme::alpha(colors.text, 0.0),
        fill: Color::TRANSPARENT,
        ink: colors.overlay,
        hover: colors.surface0,
        press: Color::TRANSPARENT,
        focus: colors.mauve,
    }
}

fn card_secondary(state: &mut AppState, id: Id, press: rune::PointerPress) {
    if theme::is_mobile_width(state.width) {
        long_press_card(state, id);
    } else {
        open_card_menu(state, id, press);
    }
}

impl AppState {
    fn card_double_click(&mut self, id: Id, tx: &mut Tx) {
        let toggled = self.browse.toggled_tap();
        self.browse.set_toggled_tap(false);
        let selecting_now =
            self.browse.selecting() && theme::is_mobile_width(self.width);
        if toggled || selecting_now {
            return;
        }
        let Some(note_id) = self.browse.rows.get(&id).map(|row| row.note.id)
        else {
            return;
        };
        if self.edit_card(id, note_id) {
            tx.instant();
        }
    }
}

fn open_card_action(state: &mut AppState, id: Id, tx: &Tx) {
    let at = press_point(state, tx);
    open_card_menu(state, id, at);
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
        components::Button::new(style, Tone::Neutral, &icons::X)
            .app("Clear search")
            .key("browse-empty-clear")
            .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                dispatch(state, &UiAction::ClearBrowseSearch, tx);
            })
    };
    let action = if problem.is_some() {
        (!state.browse.search.text.trim().is_empty()).then(clear_search)
    } else if filtered {
        Some(clear_search())
    } else {
        Some(
            components::Button::new(style, Tone::Primary, &icons::PLUS)
                .app("Add card")
                .key("browse-empty-add")
                .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                    dispatch(state, &UiAction::OpenAdd, tx);
                }),
        )
    };
    let mut empty = components::EmptyState::new(style, "browse-empty", glyph)
        .title(title)
        .detail(detail);
    if let Some(button) = action {
        empty = empty.action(button);
    }
    empty.build().grow(1.0)
}
