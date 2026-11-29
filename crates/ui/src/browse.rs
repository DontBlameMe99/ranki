//! Browse screen: card table, search, and the card detail panel.

mod data;
mod table;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use ranki_model::Id;
use rune::{
    Cx, El, GrowthSpec, Key, KeyEvent, PointerPress, ScrollSpec, TextEdit,
    TextStyle, Tx, col, el, row, text, text_input,
};
use rune_kit as kit;
use rune_kit::ScrollBar;

use self::{
    data::{
        ACTION_WIDTH, BrowseEntry, BrowseHit, BrowserRow, CARD_HEIGHT,
        DECK_COLUMN, DUE_COLUMN, PREVIEW_WIDTH, STACKED_DETAIL_HEIGHT,
        TABLE_MIN_HEIGHT, browse_expand_paths, build_browse_entries,
        ensure_card_loaded, load_visible_rows, plain_text, sort_browse_cards,
    },
    table::{card_row, cell, empty_state, group_row, meta},
};
use crate::{
    add_card,
    app::View,
    app::{Confirmation, State as AppState, ToastKind, UiAction},
    card_view, components, icons,
    theme::{self, Style},
};
/// Delay between a search edit and running the query, in seconds.
const DEBOUNCE: f64 = 0.120;
/// Card rows loaded when a search first opens, before layout reports the viewport.
const INITIAL_ROWS: usize = 64;

#[derive(Clone, Debug)]
struct CardMenu {
    id: Id,
    note_id: Id,
    front: String,
    at: PointerPress,
}

#[derive(Default)]
pub struct State {
    pub search: TextEdit,
    pub hits: Vec<BrowseHit>,
    pub entries: Vec<BrowseEntry>,
    pub rows: HashMap<Id, BrowserRow>,
    pub expanded: HashSet<String>,
    pub last_query: Option<String>,
    pub selected: Option<Id>,
    pub error: Option<String>,
    /// Bumped whenever a new query or a reload starts, so old results are dropped.
    pub generation: u64,
    /// Bumped whenever the visible entry list is rebuilt.
    pub revision: u64,
    /// Entry range last reported by the virtual table.
    pub visible: Range<usize>,
    pub loading: bool,
    /// Query and collection stamp behind the cached hits.
    pub query: Option<String>,
    pub modified: Option<i64>,
    query_due: Option<f64>,
    menu: Option<CardMenu>,
}

/// Invalidates the cached result set and rebuilds it from the current query.
pub fn refresh(state: &mut AppState) {
    state.browse.mark_stale();
    refresh_browse(state);
    state.browse.search.focused = true;
}

/// Called from the app's poll loop. Runs a query once its debounce expires,
/// or immediately after an explicit refresh invalidated the cache.
pub fn tick(state: &mut AppState, now: f64) -> bool {
    if state.browse.query_due.is_some_and(|due| now < due) {
        return false;
    }
    let needs_query = state.browse.query.as_deref()
        != Some(state.browse.search.text.as_str())
        || state.browse.modified != Some(state.collection_modified);
    if !needs_query {
        state.browse.query_due = None;
        return false;
    }
    state.browse.query_due = None;
    refresh_browse(state);
    true
}

fn schedule_refresh(state: &mut AppState, tx: &mut Tx) {
    let due = state.clock + DEBOUNCE;
    state.browse.generation = state.browse.generation.wrapping_add(1);
    state.browse.query_due = Some(due);
    state.browse.loading = true;
    state.browse.error = None;
    tx.wake_at(due);
}

fn refresh_browse(state: &mut AppState) {
    let generation = state.browse.generation;
    let query = state.browse.search.text.clone();
    state.browse.menu = None;
    if state.browse.query.as_deref() == Some(query.as_str())
        && state.browse.modified == Some(state.collection_modified)
    {
        state.browse.loading = false;
        return;
    }
    let query_changed =
        state.browse.last_query.as_deref() != Some(query.as_str());
    if query_changed {
        state.browse.last_query = Some(query.clone());
    }

    let mut matches = match state.store.browse_cards(&query) {
        Ok(found) => found,
        Err(error) => {
            state.browse.hits.clear();
            state.browse.entries.clear();
            state.browse.rows.clear();
            if query_changed {
                state.browse.expanded.clear();
            }
            state.browse.selected = None;
            state.browse.error =
                Some(format!("Could not search cards: {error}"));
            state.browse.query = None;
            state.browse.modified = None;
            state.browse.loading = false;
            return;
        }
    };
    sort_browse_cards(&mut matches);
    let paths = state
        .decks
        .iter()
        .map(|deck| (deck.id, deck.name.clone()))
        .collect::<HashMap<_, _>>();
    let hits = matches
        .into_iter()
        .map(|card| BrowseHit {
            card_id: card.card_id,
            deck_path: paths
                .get(&card.deck_id)
                .cloned()
                .unwrap_or_else(|| format!("Deck {}", card.deck_id)),
        })
        .collect::<Vec<_>>();

    if !hits
        .iter()
        .any(|hit| state.browse.selected == Some(hit.card_id))
    {
        state.browse.selected = hits.first().map(|hit| hit.card_id);
    }
    if query_changed {
        state.browse.expanded = browse_expand_paths(&hits);
    }
    state.browse.hits = hits;
    state.browse.rows.clear();
    state.browse.visible = 0..0;
    rebuild_browse_entries(state);
    state.browse.error = None;
    let _ = load_visible_rows(state, 0..INITIAL_ROWS);
    if let Some(id) = state.browse.selected {
        let _ = ensure_card_loaded(state, id);
    }
    if state.browse.generation != generation {
        return;
    }
    state.browse.query = Some(query);
    state.browse.modified = Some(state.collection_modified);
    state.browse.loading = false;
}

fn rebuild_browse_entries(state: &mut AppState) {
    state.browse.entries =
        build_browse_entries(&state.browse.hits, &state.browse.expanded);
    state.browse.revision = state.browse.revision.wrapping_add(1);
}

/// Keeps Up and Down selecting cards while the search field has focus.
fn navigation_keys(
    state: &mut AppState,
    event: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if state.confirmation.is_some() || state.help_open {
        return false;
    }
    let action = if event.key == Key::Up {
        UiAction::BrowseUp
    } else if event.key == Key::Down {
        UiAction::BrowseDown
    } else {
        return false;
    };
    handle(state, action, tx);
    true
}
impl State {
    pub fn mark_stale(&mut self) {
        self.query = None;
        self.modified = None;
        self.generation = self.generation.wrapping_add(1);
        self.loading = false;
        self.query_due = None;
    }

    pub fn view(&self, state: &AppState, _cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let appearance = state.theme();
        let kit = state.kit();
        let wide = theme::page_width(state.width, theme::NAV_WIDTH) >= 900.0;
        let gap = if theme::is_mobile_width(state.width) {
            theme::SPACE_RELATED
        } else {
            theme::SPACE_SECTION
        };
        let header = row()
            .w_full()
            .items_center()
            .justify_between()
            .gap(theme::SPACE_BLOCK)
            .child(
                text("Browse")
                    .font(TextStyle::new(32.0, 700.0))
                    .color(colors.text),
            )
            .child(self.search_field(state, appearance));
        let table = self.table(state, &kit);
        let detail = self.detail(state, wide);
        let body = if wide {
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(gap)
                .child(table)
                .child(detail)
        } else {
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(gap)
                .child(table)
                .child(detail)
        };
        col()
            .w_full()
            .h_full()
            .fill(colors.base)
            .px(theme::PAGE_X)
            .py(theme::PAGE_Y)
            .gap(gap)
            .on_key_preview(navigation_keys)
            .child(header)
            .child(body)
    }

    fn search_field(&self, state: &AppState, appearance: theme::Theme) -> El {
        let colors = state.colors();
        let width = if theme::is_mobile_width(state.width) {
            180.0
        } else {
            (state.width - 180.0).clamp(180.0, 460.0)
        };
        let pending = self.loading.then(|| {
            text("Searching...")
                .font(TextStyle::new(12.0, 400.0))
                .color(colors.subtext)
        });
        row()
            .key("browse-search")
            .h(44.0)
            .w(width)
            .max_w(460.0)
            .px(theme::SPACE_RELATED)
            .gap(theme::SPACE_GROUP)
            .items_center()
            .radius(12.0)
            .fill(colors.surface0)
            .child(components::icon(&icons::SEARCH, 18.0, colors.overlay))
            .child(
                text_input(&self.search, TextStyle::new(14.0, 400.0))
                    .key("browse-search-input")
                    .label("Search cards")
                    .single_line()
                    .grow(1.0)
                    .min_w(0.0)
                    .color(colors.text)
                    .placeholder(
                        "Search name, tag",
                        theme::placeholder_color(appearance),
                    )
                    .caret(colors.text, theme::alpha(colors.mauve, 0.3))
                    .on_edit(|state: &mut AppState| &mut state.browse.search)
                    .on_input_change(schedule_refresh),
            )
            .children(pending)
    }

    #[expect(
        clippy::excessive_nesting,
        clippy::too_many_lines,
        reason = "each table line is built from one grouped result entry"
    )]
    fn table(&self, state: &AppState, kit: &kit::Kit) -> El {
        let style = Style::new(state.colors(), state.theme());
        let colors = style.colors;
        let header = row()
            .key("browse-header")
            .sticky_top(0.0)
            .h(34.0)
            .w_full()
            .px(theme::SPACE_BLOCK)
            .gap(theme::SPACE_GROUP)
            .items_center()
            .fill(colors.mantle)
            .border_sides([0.0, 0.0, 1.0, 0.0], colors.surface0)
            .child(cell("QUESTION", None, colors))
            .child(cell("DECK", Some(DECK_COLUMN), colors))
            .child(cell("DUE", Some(DUE_COLUMN), colors))
            .child(el().w(ACTION_WIDTH));
        let mut table = col()
            .key("browse-table")
            .w_full()
            .grow(1.0)
            .h_full()
            .min_h(TABLE_MIN_HEIGHT)
            .radius(20.0)
            .fill(colors.mantle)
            .border(1.0, colors.surface0)
            .clip_rounded(20.0)
            .scroll(ScrollSpec::default())
            .child(header);
        let rows = col()
            .key("browse-rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                state.browse.entries.len(),
                CARD_HEIGHT,
                |app: &AppState, index| {
                    let Some(entry) = app.browse.entries.get(index) else {
                        return Cow::Borrowed("browse-row-missing");
                    };
                    match entry {
                        BrowseEntry::Group(group) => {
                            Cow::Owned(format!("browse-group-{}", group.path))
                        }
                        BrowseEntry::Card { row } => Cow::Owned(format!(
                            "browse-row-{}",
                            app.browse
                                .hits
                                .get(*row)
                                .map_or(0, |hit| hit.card_id)
                        )),
                    }
                },
                |app: &AppState, index| {
                    let Some(entry) = app.browse.entries.get(index) else {
                        return el();
                    };
                    let colors = app.colors();
                    match entry {
                        BrowseEntry::Group(group) => group_row(group, colors),
                        BrowseEntry::Card { row } => {
                            let Some(id) = app
                                .browse
                                .hits
                                .get(*row)
                                .map(|hit| hit.card_id)
                            else {
                                return el();
                            };
                            let Some(row) = app.browse.rows.get(&id) else {
                                return el().h(CARD_HEIGHT).w_full();
                            };
                            card_row(
                                id,
                                row,
                                app.browse.selected == Some(id),
                                colors,
                            )
                        }
                    }
                },
            )
            .virtual_rows_version(self.revision)
            .on_visible_rows(|app: &mut AppState, range| {
                load_visible_rows(app, range)
            });
        table.push_child(rows);
        if self.hits.is_empty() {
            table.push_child(empty_state(state, style, self.error.as_deref()));
        }
        table.scroll_bar_styled(kit::ScrollBarStyle::from_kit(kit))
    }

    fn detail(&self, state: &AppState, side: bool) -> El {
        let colors = state.colors();
        let kit = state.kit();
        let detail_key = self
            .selected
            .map_or_else(String::new, |id| format!("-{id}"));
        let mut detail = col()
            .key(format!("browse-detail{detail_key}"))
            .w(if side { PREVIEW_WIDTH } else { 0.0 })
            .min_w(0.0)
            .h(if side { 0.0 } else { STACKED_DETAIL_HEIGHT })
            .gap(theme::SPACE_BLOCK)
            .padding(theme::SPACE_SECTION)
            .radius(20.0)
            .fill(colors.mantle)
            .border(1.0, colors.surface0)
            .scroll(ScrollSpec::default());
        if side {
            detail = detail.h_full();
        } else {
            detail = detail.w_full();
        }
        let Some(id) = self.selected else {
            detail.push_child(
                col().grow(1.0).center().child(
                    text("Select a card to preview it")
                        .font(TextStyle::new(13.0, 400.0))
                        .color(colors.subtext),
                ),
            );
            return detail
                .scroll_bar_styled(kit::ScrollBarStyle::from_kit(&kit));
        };
        let Some(row) = self.rows.get(&id) else {
            return detail
                .scroll_bar_styled(kit::ScrollBarStyle::from_kit(&kit));
        };
        detail.push_child(
            text("Card preview")
                .font(TextStyle::new(16.0, 600.0))
                .color(colors.text),
        );
        detail.push_child(meta("Deck", &row.deck, colors));
        detail.push_child(meta("Note type", &row.model, colors));
        let labels: &[String] = state
            .models
            .iter()
            .find(|model| model.id == row.note.model_id)
            .map_or(&[], |model| model.fields.as_slice());
        detail = labels.iter().zip(row.note.fields.iter()).fold(
            detail,
            |panel, (label, value)| {
                panel.child(field_preview(state, label, value, colors))
            },
        );
        detail.push_child(components::divider(colors.surface0));
        detail.scroll_bar_styled(kit::ScrollBarStyle::from_kit(&kit))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the module contract fixes the overlay signature"
    )]
    pub fn overlays(
        &self,
        _state: &AppState,
        _cx: &mut Cx<AppState>,
        layer: &mut Vec<El>,
        kit: &kit::Kit,
    ) {
        let Some(menu) = &self.menu else {
            return;
        };
        let id = menu.id;
        let note_id = menu.note_id;
        let front = menu.front.clone();
        let _ = kit::Menu::new(format!("browse-card-menu-{id}"))
            .label("Card actions")
            .at(menu.at.x, menu.at.y)
            .item(
                kit::MenuItem::new("Edit")
                    .key("browse-edit")
                    .icon(&icons::PENCIL)
                    .on_select_tx(move |state: &mut AppState, tx: &mut Tx| {
                        state.browse.menu = None;
                        add_card::edit_note(state, id, note_id, tx);
                    }),
            )
            .separator()
            .item(
                kit::MenuItem::new("Remove")
                    .key("browse-remove")
                    .icon(&icons::TRASH)
                    .danger(true)
                    .on_select_tx(move |state: &mut AppState, _tx: &mut Tx| {
                        state.browse.menu = None;
                        state.confirmation = Some(Confirmation::RemoveCard {
                            id,
                            front: front.clone(),
                        });
                    }),
            )
            .on_close(|state: &mut AppState| state.browse.menu = None)
            .build(kit, layer);
    }
}

/// One note field with the images it references, so a card preview shows what
/// the card shows.
#[expect(
    clippy::too_many_arguments,
    reason = "a field preview is its label, value, and the palette"
)]
fn field_preview(
    state: &AppState,
    label: &str,
    value: &str,
    colors: theme::Palette,
) -> El {
    let mut block = col().w_full().gap(theme::SPACE_GROUP).child(meta(
        label,
        &plain_text(value),
        colors,
    ));
    let refs = card_view::media_refs(value);
    if refs.is_empty() {
        return block;
    }
    block = block.child(card_view::media_column(
        state,
        &refs,
        colors,
        180.0,
        PREVIEW_WIDTH - 2.0 * theme::SPACE_SECTION,
    ));
    block
}

fn toggle_group(state: &mut AppState, path: &str) {
    if !state.browse.expanded.remove(path) {
        let _ = state.browse.expanded.insert(path.to_owned());
    }
    rebuild_browse_entries(state);
    let visible = state.browse.visible.clone();
    let _ = load_visible_rows(state, visible);
}

fn select_card(state: &mut AppState, id: Id) {
    if state.browse.selected != Some(id) {
        state.browse.selected = Some(id);
        let _ = ensure_card_loaded(state, id);
    }
}

fn open_card_menu(state: &mut AppState, id: Id, at: PointerPress) {
    if state.browse.menu.as_ref().is_some_and(|menu| menu.id == id) {
        state.browse.menu = None;
        return;
    }
    let Some((note_id, front)) = state
        .browse
        .rows
        .get(&id)
        .map(|row| (row.note.id, row.preview.clone()))
    else {
        return;
    };
    state.browse.selected = Some(id);
    state.browse.menu = Some(CardMenu {
        id,
        note_id,
        front,
        at,
    });
}

#[expect(
    clippy::needless_pass_by_value,
    clippy::wildcard_enum_match_arm,
    reason = "the action contract takes ownership and ignores unrelated actions"
)]
pub fn handle(state: &mut AppState, action: UiAction, tx: &mut Tx) {
    match action {
        UiAction::ClearBrowseSearch => {
            state.browse.search.clear();
            schedule_refresh(state, tx);
            tx.focus("browse-search-input", true);
        }
        UiAction::BrowseUp | UiAction::BrowseDown
            if state.view == View::Browse =>
        {
            let step = if action == UiAction::BrowseUp { -1 } else { 1 };
            move_selection(state, step, tx);
        }
        _ => {}
    }
}

/// Moves the table selection by `step` card rows, skipping group rows.
fn move_selection(state: &mut AppState, step: isize, tx: &mut Tx) {
    let cards = state
        .browse
        .entries
        .iter()
        .filter_map(|entry| match entry {
            BrowseEntry::Card { row } => {
                state.browse.hits.get(*row).map(|hit| hit.card_id)
            }
            BrowseEntry::Group(_) => None,
        })
        .collect::<Vec<_>>();
    if cards.is_empty() {
        return;
    }
    let selected = cards
        .iter()
        .position(|id| Some(*id) == state.browse.selected);
    let last = cards.len().saturating_sub(1);
    let next = match selected {
        Some(position) if step < 0 => {
            position.saturating_sub(step.unsigned_abs())
        }
        Some(position) => {
            position.saturating_add(step.unsigned_abs()).min(last)
        }
        None if step < 0 => last,
        None => 0,
    };
    if let Some(id) = cards.get(next) {
        select_card(state, *id);
        tx.scroll_into_view_in("browse-rows", format!("browse-row-{id}"));
    }
}

/// Removes a card, reloads the collection, and reports the result.
pub fn remove_card(state: &mut AppState, id: Id, _tx: &mut Tx) {
    match state.store.remove_card(id) {
        Ok(()) => {
            state.browse.selected = None;
            let _ = state.browse.rows.remove(&id);
            state.browse.menu = None;
            state.reload_collection();
            refresh(state);
            state.toast(ToastKind::Success, "Card removed");
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not remove card: {error}"),
            );
        }
    }
}
