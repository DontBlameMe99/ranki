//! Browse screen: card table, search, and the card detail panel.

mod data;
mod icons;
mod metrics;
mod table;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::thread;

use ranki_model::{BrowseCard, Id, Store};
use ranki_storage::ReopeningCollection;
use rune::{
    Align, Cx, El, GrowthSpec, Key, KeyEvent, PointerPress, ScrollSpec, Spring,
    SpringPair, TextEdit, TextStyle, Transition, Tx, col, el, row, text,
    text_input,
};
use rune_kit as kit;
use rune_kit::ScrollBar;

use self::{
    data::{
        BrowseEntry, BrowseHit, BrowserRow, build_browse_entries,
        ensure_card_loaded, load_visible_rows, sort_browse_cards,
    },
    metrics::{
        FIELD_BORDER, FIELD_PAD_X, FIELD_PAD_Y, GRID_GAP, HEADER_GAP,
        MOBILE_PREVIEW_MIN_HEIGHT, PAGE_GAP, PAGE_MAX_WIDTH,
        PAGE_PAD_BOTTOM_DESKTOP, PAGE_PAD_BOTTOM_MOBILE, PAGE_PAD_TOP_DESKTOP,
        PAGE_PAD_TOP_MOBILE, PAGE_PAD_X_DESKTOP, PAGE_PAD_X_MOBILE,
        PANEL_RADIUS, PREVIEW_GAP, PREVIEW_KV_GAP, PREVIEW_STICKY_TOP,
        PREVIEW_WIDTH, ROW_MIN_HEIGHT, SEARCH_HEIGHT, SEARCH_ICON_X,
        SEARCH_RADIUS, SEARCH_TEXT_X, SEARCH_WIDTH, TABLE_MIN_HEIGHT,
        TITLE_SIZE, TITLE_TRACKING, columns, is_wide,
    },
    table::{card_row, empty_state, group_row, header_row},
};
use crate::{
    add_card,
    app::View,
    app::{Confirmation, State as AppState, ToastKind, UiAction},
    browse::icons::SEARCH,
    card_view, components,
    icons::{PENCIL, TRASH},
    theme::{self, Style},
};
/// Delay between a search edit and running the query, in seconds.
const DEBOUNCE: f64 = 0.120;
/// Card rows loaded when a search first opens, before layout reports the viewport.
const INITIAL_ROWS: usize = 64;
/// Minimum table width needed for the desktop row columns and card indent.
const MIN_WIDE_TABLE_WIDTH: f32 = 420.0;
/// How often a visible Browse screen asks to be woken while a query is in flight.
const IN_FLIGHT_POLL_SECONDS: f64 = 0.05;
/// Layout spring for a deck closing in the browse table, about half the default reflow.
const COLLAPSE_MOTION: Spring = Spring::new(0.2, 0.0);
/// Presence spring for rows leaving with a closed deck, matched to the reflow.
const COLLAPSE_EXIT_MOTION: Spring = Spring::new(0.16, 0.0);

pub type BrowseResult = Result<Vec<BrowseCard>, String>;

pub struct QueryResult {
    pub generation: u64,
    pub query: String,
    pub modified: i64,
    pub result: BrowseResult,
}

type PendingResult = Arc<Mutex<Option<QueryResult>>>;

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
    /// Result published by the debounced worker query.
    result: PendingResult,
    /// Generation of the query in flight on a worker, if any.
    in_flight: Option<u64>,
    #[cfg(test)]
    pub dispatches: usize,
    query_due: Option<f64>,
    menu: Option<CardMenu>,
}

/// Invalidates the cached result set and rebuilds it from the current query.
pub fn refresh(state: &mut AppState) {
    state.browse.mark_stale();
    refresh_browse(state);
    state.browse.search.focused = true;
}

/// Called from the app's poll loop. Commits a finished worker result, dispatches
/// one query once its debounce expires, and keeps asking for wakes while that
/// query is in flight.
pub fn tick(state: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    if state.view != View::Browse {
        return false;
    }
    let mut changed = poll(state);
    if state.browse.query_due.is_none_or(|due| now >= due) {
        state.browse.query_due = None;
        let needs_query = state.browse.query.as_deref()
            != Some(state.browse.search.text.as_str())
            || state.browse.modified != Some(state.collection_modified);
        if needs_query
            && state.browse.in_flight != Some(state.browse.generation)
        {
            dispatch_query(state);
            changed = true;
        }
    }
    if state.browse.in_flight == Some(state.browse.generation) {
        tx.wake_at(now + IN_FLIGHT_POLL_SECONDS);
    }
    changed
}

fn schedule_refresh(state: &mut AppState, tx: &mut Tx) {
    let due = state.clock + DEBOUNCE;
    state.browse.generation = state.browse.generation.wrapping_add(1);
    state.browse.in_flight = None;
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
    let result = state.store.browse_cards(&query).map_err(|e| e.to_string());
    apply_query(
        state,
        generation,
        QueryResult {
            generation,
            query,
            modified: state.collection_modified,
            result,
        },
    );
}

/// Starts one worker read on the debounced path. The store is opened inside the
/// worker and dropped as soon as the call returns, so no connection is held
/// while the window is idle.
fn dispatch_query(state: &mut AppState) {
    let generation = state.browse.generation;
    let query = state.browse.search.text.clone();
    let modified = state.collection_modified;
    state.browse.in_flight = Some(generation);
    #[cfg(test)]
    {
        state.browse.dispatches = state.browse.dispatches.saturating_add(1);
    }
    let slot = Arc::clone(&state.browse.result);
    let collection = state.options.paths.collection.clone();
    let worker_query = query.clone();
    let spawned = thread::Builder::new()
        .name(String::from("ranki-browse"))
        .spawn(move || {
            let store = ReopeningCollection::new(&collection);
            let result = store
                .browse_cards(&worker_query)
                .map_err(|error| error.to_string());
            publish(
                &slot,
                QueryResult {
                    generation,
                    query: worker_query,
                    modified,
                    result,
                },
            );
        });
    if spawned.is_err() {
        state.browse.in_flight = None;
        let result = state
            .store
            .browse_cards(&query)
            .map_err(|error| error.to_string());
        apply_query(
            state,
            generation,
            QueryResult {
                generation,
                query,
                modified,
                result,
            },
        );
    }
}

fn publish(slot: &PendingResult, payload: QueryResult) {
    let Ok(mut guard) = slot.lock() else {
        return;
    };
    let generation = payload.generation;
    if guard
        .as_ref()
        .is_none_or(|current| current.generation <= generation)
    {
        *guard = Some(payload);
    }
}

/// Commits a finished worker result on the UI thread, if it is still current.
pub fn poll(state: &mut AppState) -> bool {
    let received = state
        .browse
        .result
        .lock()
        .ok()
        .and_then(|mut guard| guard.take());
    let Some(result) = received else {
        return false;
    };
    let generation = result.generation;
    if generation != state.browse.generation {
        return false;
    }
    if state.browse.in_flight == Some(generation) {
        state.browse.in_flight = None;
    }
    apply_query(state, generation, result);
    true
}

#[cfg(test)]
pub fn queue_result(state: &AppState, payload: QueryResult) {
    publish(&state.browse.result, payload);
}

fn apply_query(state: &mut AppState, generation: u64, payload: QueryResult) {
    let QueryResult {
        query,
        modified,
        result,
        ..
    } = payload;
    let query_changed =
        state.browse.last_query.as_deref() != Some(query.as_str());
    if query_changed {
        state.browse.last_query = Some(query.clone());
    }

    let mut matches = match result {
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
        state.browse.expanded.clear();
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
    state.browse.modified = Some(modified);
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
fn content_width(state: &AppState, pad_x: f32) -> f32 {
    let nav_width = theme::nav_width(
        state.options.ui_state.nav_width.unwrap_or(theme::NAV_WIDTH),
    );
    (state.width
        - theme::visible_nav_width(state.width, nav_width)
        - 2.0 * pad_x)
        .max(0.0)
}

impl State {
    pub(crate) fn restore_ui(
        &mut self,
        expanded: &[String],
        selected: Option<Id>,
    ) {
        self.expanded = expanded.iter().cloned().collect();
        self.selected = selected;
    }

    pub fn mark_stale(&mut self) {
        self.query = None;
        self.modified = None;
        self.generation = self.generation.wrapping_add(1);
        self.loading = false;
        self.query_due = None;
        self.in_flight = None;
        if let Ok(mut guard) = self.result.lock() {
            *guard = None;
        }
    }

    #[cfg(test)]
    pub fn menu_id(&self) -> Option<Id> {
        self.menu.as_ref().map(|menu| menu.id)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the shell builds header, table, preview, and responsive body"
    )]
    pub fn view(&self, state: &AppState, _cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let appearance = state.theme();
        let kit = state.kit();
        let compact = theme::compact_content(state.width);
        let (pad_x, pt, pb) = theme::page_padding(compact);
        let mobile = theme::is_mobile_width(state.width);
        let content_width = content_width(state, pad_x);
        let header_inline = content_width >= SEARCH_WIDTH + HEADER_GAP + 100.0;
        let table_width = content_width - PREVIEW_WIDTH - GRID_GAP;
        let wide = is_wide(state.width) && table_width >= MIN_WIDE_TABLE_WIDTH;
        let header_height = if header_inline {
            SEARCH_HEIGHT
        } else {
            35.0 + HEADER_GAP + SEARCH_HEIGHT
        };
        let table_columns = columns(wide);
        let available_height = if wide {
            state.height
                - PAGE_PAD_TOP_DESKTOP
                - PAGE_PAD_BOTTOM_DESKTOP
                - header_height
                - PAGE_GAP
        } else {
            state.height
                - PAGE_PAD_TOP_MOBILE
                - PAGE_PAD_BOTTOM_MOBILE
                - theme::MOBILE_NAV_HEIGHT
                - header_height
                - PAGE_GAP
                - GRID_GAP
                - TABLE_MIN_HEIGHT
        };
        let page_scroll = !wide
            && available_height + PAGE_PAD_BOTTOM_MOBILE
                < MOBILE_PREVIEW_MIN_HEIGHT;
        let title = Self::title(colors);
        let search = self.search_field(state, appearance, content_width);
        let header = if header_inline {
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(HEADER_GAP)
                .child(title)
                .child(search)
        } else {
            col().w_full().gap(HEADER_GAP).child(title).child(search)
        };
        let table = self.table(state, &kit, table_columns, page_scroll);
        let page_cap = PAGE_MAX_WIDTH
            - 2.0
                * (if mobile {
                    PAGE_PAD_X_MOBILE
                } else {
                    PAGE_PAD_X_DESKTOP
                });
        let panel_width = if wide {
            PREVIEW_WIDTH
        } else {
            content_width.min(page_cap)
        };
        // The field border is painted inside the box, so the last term is a
        // margin rather than layout room.
        let field_width = (panel_width
            - 2.0 * theme::PANEL_PADDING
            - 2.0 * FIELD_PAD_X
            - 2.0 * FIELD_BORDER)
            .max(0.0);
        let detail = self.detail(state, wide, available_height, field_width);
        let body = if wide {
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .min_w(0.0)
                .gap(GRID_GAP)
                .items_start()
                .child(table)
                .child(detail)
        } else {
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .min_w(0.0)
                .scroll(ScrollSpec::default())
                .gap(GRID_GAP)
                .child(table)
                .child(detail)
        };
        col()
            .key("browse-page")
            .w_full()
            .h_full()
            .fill(colors.mantle)
            .px(pad_x)
            .pt(pt)
            .pb(pb)
            .gap(PAGE_GAP)
            .items_center()
            .on_key_preview(navigation_keys)
            .child(
                col()
                    .w_full()
                    .max_w(page_cap)
                    .grow(1.0)
                    .min_h(0.0)
                    .min_w(0.0)
                    .gap(PAGE_GAP)
                    .child(header)
                    .child(body),
            )
    }

    fn title(colors: theme::Palette) -> El {
        components::page_title("Browse", colors.text)
            .key("browse-title")
            .font(TextStyle::new(TITLE_SIZE, 700.0).tracking(TITLE_TRACKING))
            .color(colors.text)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the search field needs state, appearance, and measured width"
    )]
    fn search_field(
        &self,
        state: &AppState,
        appearance: theme::Theme,
        content_width: f32,
    ) -> El {
        let colors = state.colors();
        let width = SEARCH_WIDTH.min(content_width);
        let mut shell = components::search_shell(colors, width)
            .key("browse-search")
            .h(SEARCH_HEIGHT)
            .w(width)
            .max_w(SEARCH_WIDTH)
            .px(0.0)
            .gap(0.0)
            .items_center()
            .radius(SEARCH_RADIUS)
            .fill(colors.base)
            .border(1.0, colors.surface0)
            .focus_ring(2.0, 2.0, colors.mauve)
            .child(
                el().absolute(SEARCH_ICON_X, (SEARCH_HEIGHT - 18.0) / 2.0)
                    .child(components::icon(&SEARCH, 18.0, colors.subtext)),
            );
        shell = shell.child(
            text_input(&self.search, theme::text_style(15.0, 400.0))
                .key("browse-search-input")
                .label("Search decks and cards")
                .single_line()
                .align_y(Align::Center)
                .grow(1.0)
                .min_w(0.0)
                .pl(SEARCH_TEXT_X)
                .pr(16.0)
                .color(colors.text)
                .placeholder(
                    "Search name, tag",
                    theme::placeholder_color(appearance),
                )
                .caret(colors.text, theme::alpha(colors.mauve, 0.3))
                .on_edit(|state: &mut AppState| &mut state.browse.search)
                .on_input_change(schedule_refresh),
        );
        shell
    }

    #[expect(
        clippy::excessive_nesting,
        clippy::too_many_lines,
        reason = "each table line is built from one grouped result entry"
    )]
    #[expect(
        clippy::too_many_arguments,
        reason = "the table needs the precomputed column widths"
    )]
    fn table(
        &self,
        state: &AppState,
        kit: &kit::Kit,
        columns: (f32, f32, f32),
        page_scroll: bool,
    ) -> El {
        let style = Style::new(state.colors(), state.theme());
        let colors = style.colors;
        let mut table = col()
            .key("browse-table")
            .w_full()
            .min_h(TABLE_MIN_HEIGHT)
            .min_w(0.0)
            .radius(theme::PANEL_RADIUS)
            .fill(colors.base)
            .border(1.0, colors.surface0)
            .clip_rounded(theme::PANEL_RADIUS);
        if !page_scroll {
            table = table.grow(1.0).h_full().scroll(ScrollSpec::default());
        }
        if !self.hits.is_empty() {
            table = table.child(header_row(columns, colors, !page_scroll));
        }
        let line_columns = columns;
        let exit_offsets = collapse_offsets(state);
        let rows = col()
            .key("browse-rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                state.browse.entries.len(),
                ROW_MIN_HEIGHT,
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
                move |app: &AppState, index| {
                    let Some(entry) = app.browse.entries.get(index) else {
                        return el();
                    };
                    let colors = app.colors();
                    let exit_offset =
                        exit_offsets.get(index).copied().unwrap_or(0.0);
                    match entry {
                        BrowseEntry::Group(group) => {
                            group_row(group, line_columns, colors, exit_offset)
                        }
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
                                return el().h(ROW_MIN_HEIGHT).w_full();
                            };
                            card_row(
                                id,
                                row,
                                app.browse.selected == Some(id),
                                line_columns,
                                colors,
                                exit_offset,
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
        if page_scroll {
            table
        } else {
            table.scroll_bar_styled(kit::ScrollBarStyle::from_kit(kit))
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one preview panel builds the breadcrumb, key values, and fields"
    )]
    #[expect(
        clippy::too_many_arguments,
        reason = "the preview needs state, width, the measured height, and the field width"
    )]
    fn detail(
        &self,
        state: &AppState,
        wide: bool,
        available_height: f32,
        field_width: f32,
    ) -> El {
        let colors = state.colors();
        let min_height = if wide { 0.0 } else { MOBILE_PREVIEW_MIN_HEIGHT };
        let kit = state.kit();
        let detail_key = self
            .selected
            .map_or_else(String::new, |id| format!("-{id}"));
        let mut detail = col()
            .key(format!("browse-detail{detail_key}"))
            .w(if wide { PREVIEW_WIDTH } else { 0.0 })
            .min_w(0.0)
            .gap(PREVIEW_GAP)
            .padding(theme::PANEL_PADDING)
            .radius(PANEL_RADIUS)
            .fill(colors.base)
            .border(1.0, colors.surface0);
        let page_scroll = !wide
            && available_height + PAGE_PAD_BOTTOM_MOBILE
                < MOBILE_PREVIEW_MIN_HEIGHT;
        if !page_scroll {
            detail = detail
                .max_h(available_height.max(min_height))
                .scroll(ScrollSpec::default());
        }
        if wide {
            detail = detail.sticky_top(PREVIEW_STICKY_TOP);
        } else {
            detail = detail.w_full().min_h(MOBILE_PREVIEW_MIN_HEIGHT);
        }
        let Some(id) = self.selected else {
            detail.push_child(
                col().grow(1.0).center().child(
                    text("Select a card to preview it")
                        .font(theme::TEXT_CAPTION)
                        .color(colors.subtext),
                ),
            );
            return detail
                .scroll_bar_styled(kit::ScrollBarStyle::from_kit(&kit));
        };
        let Some(card) = self.rows.get(&id) else {
            return detail
                .scroll_bar_styled(kit::ScrollBarStyle::from_kit(&kit));
        };
        detail.push_child(
            text("Card preview")
                .key("browse-preview-title")
                .font(theme::text_style(18.0, 600.0))
                .color(colors.text),
        );
        let path = self
            .hits
            .iter()
            .find(|hit| hit.card_id == id)
            .map_or(card.deck.as_str(), |hit| hit.deck_path.as_str());
        let mut crumb = row()
            .key("browse-preview-crumb")
            .w_full()
            .gap(theme::SPACE_GROUP)
            .items_center();
        for (index, segment) in path.split("::").enumerate() {
            crumb = crumb.child(crumb_text(segment, index == 0, colors));
        }
        detail.push_child(crumb);
        detail.push_child(
            row()
                .w_full()
                .gap(PREVIEW_KV_GAP)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(detail_label("Note type", colors))
                        .child(
                            text(card.model.clone())
                                .key("browse-preview-note-type")
                                .font(TextStyle::new(15.0, 400.0))
                                .color(colors.text),
                        ),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(detail_label("Due", colors))
                        .child(
                            text(card.due.clone())
                                .key("browse-preview-due")
                                .font(TextStyle::new(15.0, 400.0))
                                .color(colors.text),
                        ),
                ),
        );
        let labels: &[String] = state
            .models
            .iter()
            .find(|model| model.id == card.note.model_id)
            .map_or(&[], |model| model.fields.as_slice());
        for (index, (label, value)) in
            labels.iter().zip(card.note.fields.iter()).enumerate()
        {
            let source = card.source.as_deref().filter(|_| index == 0);
            detail = detail.child(field_preview(
                state,
                index,
                label,
                value,
                source,
                colors,
                field_width,
            ));
        }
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
            .open(true)
            .at(menu.at.x, menu.at.y)
            .item(
                kit::MenuItem::new("Edit")
                    .key("browse-edit")
                    .icon(&PENCIL)
                    .on_select_tx(move |state: &mut AppState, tx: &mut Tx| {
                        state.browse.menu = None;
                        add_card::edit_note(state, id, note_id, tx);
                    }),
            )
            .separator()
            .item(
                kit::MenuItem::new("Remove")
                    .key("browse-remove")
                    .icon(&TRASH)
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
    reason = "a field preview needs its index, label, value, palette, and width"
)]
fn field_preview(
    state: &AppState,
    index: usize,
    label: &str,
    value: &str,
    source_tag: Option<&str>,
    colors: theme::Palette,
    field_width: f32,
) -> El {
    let key = if index == 0 {
        "browse-preview-front".to_owned()
    } else if index == 1 {
        "browse-preview-back".to_owned()
    } else {
        format!("browse-preview-field-{index}")
    };
    let (size, weight, ink, line_height) = if index == 1 {
        (20.0, 600.0, colors.mauve, 30.0)
    } else {
        (15.0, 400.0, colors.text, 22.5)
    };
    let mut content = value.to_owned();
    if let Some(tag) = source_tag {
        content.push_str(" (");
        content.push_str(tag);
        content.push(')');
    }
    let style = TextStyle::new(size, weight).lh(line_height);
    let rendered_value =
        card_view::field_view(state, &content, key, style, ink, field_width);
    let mut field_box = col()
        .w_full()
        .gap(theme::SPACE_RELATED)
        .px(FIELD_PAD_X)
        .py(FIELD_PAD_Y)
        .radius(12.0)
        .fill(colors.mantle)
        .border(FIELD_BORDER, colors.surface0)
        .child(rendered_value);
    let refs = card_view::media_refs(value);
    if !refs.is_empty() {
        field_box = field_box.child(card_view::media_column(
            state,
            &refs,
            colors,
            180.0,
            field_width,
        ));
    }
    col()
        .w_full()
        .child(detail_label(label, colors))
        .child(field_box)
}

fn detail_label(label: &str, colors: theme::Palette) -> El {
    text(label.to_owned())
        .font(TextStyle::new(12.0, 600.0).tracking(0.72))
        .text_case(rune::TextCase::Uppercase)
        .color(colors.subtext)
        .mb(6.0)
}

fn crumb_text(segment: &str, first: bool, colors: theme::Palette) -> El {
    let mut crumb = row().gap(theme::SPACE_GROUP).items_center();
    if !first {
        crumb = crumb.child(
            text("›")
                .font(TextStyle::new(14.0, 400.0))
                .color(colors.subtext),
        );
    }
    crumb.child(
        text(segment.to_owned())
            .font(TextStyle::new(14.0, 600.0))
            .color(colors.mauve)
            .truncate()
            .min_w(0.0),
    )
}

fn under(path: &str, parent: &str) -> bool {
    path == parent
        || path
            .strip_prefix(parent)
            .is_some_and(|rest| rest.starts_with("::"))
}

/// How far each row travels toward its deck header when that header closes.
fn collapse_offsets(state: &AppState) -> Vec<f32> {
    let entries = &state.browse.entries;
    let hits = &state.browse.hits;
    let mut groups: Vec<(usize, &str)> = Vec::new();
    let mut offsets = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let path = match entry {
            BrowseEntry::Group(group) => group.path.as_str(),
            BrowseEntry::Card { row } => {
                hits.get(*row).map_or("", |hit| hit.deck_path.as_str())
            }
        };
        while groups
            .last()
            .is_some_and(|(_, parent)| !under(path, parent))
        {
            groups.pop();
        }
        let steps = groups.last().map_or(0, |(group, _)| {
            index.saturating_sub(group.saturating_add(1))
        });
        let below = u16::try_from(steps).unwrap_or(u16::MAX);
        offsets.push(-(f32::from(below) * ROW_MIN_HEIGHT));
        if let BrowseEntry::Group(group) = entry {
            groups.push((index, &group.path));
        }
    }
    offsets
}

fn row_exit(offset: f32) -> Transition {
    Transition::asymmetric(
        Transition::opacity(),
        Transition::offset(0.0, offset).combined(Transition::opacity()),
    )
    .springs(SpringPair::new(COLLAPSE_MOTION, COLLAPSE_EXIT_MOTION))
}

fn toggle_group(state: &mut AppState, path: &str, tx: &mut Tx) {
    if !state.browse.expanded.remove(path) {
        let _ = state.browse.expanded.insert(path.to_owned());
    }
    rebuild_browse_entries(state);
    let visible = state.browse.visible.clone();
    let _ = load_visible_rows(state, visible);
    tx.motion(COLLAPSE_MOTION);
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
    let Some((note_id, front)) = state.browse.rows.get(&id).map(|row| {
        let full = &row.preview;
        let mut front = full.chars().take(157).collect::<String>();
        if full.chars().count() > 157 {
            front.push_str("...");
        }
        (row.note.id, front)
    }) else {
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
