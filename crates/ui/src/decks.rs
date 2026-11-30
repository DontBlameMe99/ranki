//! Decks screen: due summary, forecast, and the deck table.
#![expect(
    clippy::absolute_paths,
    clippy::excessive_nesting,
    clippy::let_and_return,
    clippy::map_unwrap_or,
    clippy::missing_const_for_fn,
    clippy::needless_pass_by_value,
    clippy::option_if_let_else,
    clippy::or_fun_call,
    clippy::redundant_clone,
    clippy::semicolon_if_nothing_returned,
    clippy::shadow_reuse,
    clippy::similar_names,
    clippy::struct_excessive_bools,
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::wildcard_enum_match_arm,
    reason = "the deck screen renders one tree of builders and routes one shared action enum"
)]

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use ranki_model::{Deck, DeckStats, Id};
use rune::{
    Cx, El, FileDialogOptions, GrowthSpec, PointerPress, ScrollSpec, TextEdit,
    Tx, col, el, row, text,
};
use rune_kit as kit;

use crate::{
    app::{Confirmation, State as AppState, ToastKind, UiAction},
    components::{self, ButtonTone},
    icons,
    theme::{self, Style},
};

const FORECAST_DAYS: usize = 7;
const ROW_HEIGHT_ESTIMATE: f32 = 60.0;
const EAGER_DECK_ROWS: usize = 128;

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// One explicit deck-table row, including virtual `A::B` parents.
#[derive(Clone, Debug)]
struct DeckRow {
    id: Option<Id>,
    path: String,
    name: String,
    depth: usize,
    stats: DeckStats,
    has_children: bool,
    expanded: bool,
    meta: String,
}

/// Where a deck menu was opened. A pointer press anchors it at that point,
/// keyboard activation anchors it to the three-dot button.
#[derive(Clone, Copy)]
pub struct MenuState {
    id: Id,
    at: Option<PointerPress>,
}

/// A package job running off the UI thread.
enum ArchiveJob {
    Import {
        path: PathBuf,
        collection: PathBuf,
        media_dir: PathBuf,
        name: String,
    },
    Export {
        path: PathBuf,
        collection: PathBuf,
        media_dir: PathBuf,
        name: String,
        id: Id,
    },
}

/// The message a finished package job leaves for the UI thread to adopt.
enum ArchiveResult {
    Import {
        name: String,
        result: Result<String, String>,
    },
    Export {
        result: Result<String, String>,
    },
}

pub struct State {
    pub search: TextEdit,
    pub menu: Option<MenuState>,
    pub stats: Vec<DeckStats>,
    pub forecast: Vec<usize>,
    pub totals: DeckStats,
    pub collection_start: i64,
    pub today: i64,
    pub stale: bool,
    pub create_open: bool,
    pub rename: Option<Id>,
    pub create_edit: TextEdit,
    job_result: Arc<Mutex<Option<ArchiveResult>>>,
    pub rename_edit: TextEdit,
    pub create_error: Option<String>,
    // `view` rebuilds this cache with only `&self`.
    rows: RefCell<Vec<DeckRow>>,
    revision: Cell<u64>,
    dirty: Cell<bool>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            search: TextEdit::new(""),
            menu: None,
            stats: Vec::new(),
            forecast: Vec::new(),
            totals: DeckStats::default(),
            collection_start: 0,
            today: 0,
            stale: false,
            create_open: false,
            rename: None,
            create_edit: TextEdit::new(""),
            job_result: Arc::new(Mutex::new(None)),
            rename_edit: TextEdit::new(""),
            create_error: None,
            rows: RefCell::new(Vec::new()),
            revision: Cell::new(0),
            dirty: Cell::new(true),
        }
    }
}

/// Recomputes the counts that drive the summary, forecast, and table.
pub fn refresh(state: &mut AppState) {
    let now = unix_now();
    let decks = state.decks.clone();
    let stats: Vec<DeckStats> = match state.store.deck_stats(now) {
        Ok(totals) => {
            let lookup = totals.into_iter().collect::<HashMap<_, _>>();
            decks
                .iter()
                .map(|deck| lookup.get(&deck.id).copied().unwrap_or_default())
                .collect()
        }
        Err(_) => decks
            .iter()
            .map(|deck| {
                state.store.stats(Some(deck.id), now).unwrap_or_default()
            })
            .collect(),
    };
    let forecast = state
        .store
        .due_forecast(FORECAST_DAYS, now)
        .unwrap_or_default();
    let names = decks
        .iter()
        .map(|deck| deck.name.as_str())
        .collect::<HashSet<_>>();
    let mut totals = DeckStats::default();
    for (deck, stat) in decks.iter().zip(stats.iter()) {
        let nested = deck.name.match_indices("::").any(|(index, _)| {
            deck.name
                .get(..index)
                .is_some_and(|prefix| names.contains(prefix))
        });
        if !nested {
            add_stats(&mut totals, *stat);
        }
    }
    let ui = &mut state.decks_ui;
    ui.stats = stats;
    ui.forecast = forecast;
    ui.totals = totals;
    ui.today =
        i64::from(state.store.timing(now).map(|t| t.days_elapsed).unwrap_or(0));
    ui.collection_start = state.store.collection_created().unwrap_or(0);
    ui.stale = false;
    ui.invalidate();
}
pub fn needs_refresh(state: &AppState) -> bool {
    if state.decks_ui.stale {
        return true;
    }
    let today = state
        .store
        .timing(unix_now())
        .map(|timing| i64::from(timing.days_elapsed))
        .unwrap_or(state.decks_ui.today);
    today != state.decks_ui.today
}

/// Adopts a finished `.apkg` job. Returns whether the screen changed.
pub fn poll(state: &mut AppState) -> bool {
    let result = state
        .decks_ui
        .job_result
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(result) = result else {
        return false;
    };
    match result {
        ArchiveResult::Import { name, result } => {
            state.import_running = false;
            match result {
                Ok(message) => {
                    state.reload_collection();
                    state.statistics.mark_stale();
                    state.browse.mark_stale();
                    refresh(state);
                    state.toast(ToastKind::Success, message);
                }
                Err(error) => state.toast(
                    ToastKind::Error,
                    format!("Could not import {name}: {error}"),
                ),
            }
        }
        ArchiveResult::Export { result } => match result {
            Ok(message) => state.toast(ToastKind::Success, message),
            Err(message) => state.toast(ToastKind::Error, message),
        },
    }
    true
}

impl State {
    pub(crate) fn invalidate(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
        self.dirty.set(true);
    }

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

    pub fn mark_stale(&mut self) {
        self.stale = true;
        self.invalidate();
    }

    pub fn view(&self, state: &AppState, _cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let style = Style::new(colors, state.theme());
        let kit = state.kit();
        let nav_width =
            state.options.ui_state.nav_width.unwrap_or(theme::NAV_WIDTH);
        let width = theme::page_width(state.width, nav_width);
        let compact = theme::compact_content(state.width);
        let (px, pt, pb) = theme::page_padding(compact);
        let scroll = kit::ScrollBar::scroll_bar(
            col()
                .key("decks-scroll")
                .w_full()
                .h_full()
                .min_h(0.0)
                .fill(colors.mantle)
                .gap(theme::SPACE_SECTION)
                .px(px)
                .pt(pt)
                .pb(pb)
                .scroll(ScrollSpec::default())
                .on_layout_tx(|s: &mut AppState, _, _| {
                    if s.decks_ui.stale {
                        refresh(s);
                    }
                })
                .child(self.header(style, compact))
                .child(self.summary(state, style, compact, width))
                .child(self.table(state, style, compact)),
            &kit,
        );
        scroll
    }

    pub fn overlays(
        &self,
        state: &AppState,
        _cx: &mut Cx<AppState>,
        layer: &mut Vec<El>,
        kit: &kit::Kit,
    ) {
        if let Some(menu) = self.menu {
            let mut builder = kit::Menu::new(format!("decks-menu-{}", menu.id))
                .label("Deck actions")
                .open(true)
                .on_close(|s: &mut AppState| s.decks_ui.menu = None)
                .item(kit::MenuItem::new("Rename").on_select_tx(
                    move |s: &mut AppState, _tx: &mut Tx| {
                        s.decks_ui.menu = None;
                        start_rename(s, menu.id);
                    },
                ))
                .item(kit::MenuItem::new("Options").on_select_tx(
                    move |s: &mut AppState, _tx: &mut Tx| {
                        s.decks_ui.menu = None;
                        crate::deck_options::open(s, menu.id);
                    },
                ))
                .separator()
                .item(kit::MenuItem::new("Export .apkg").on_select_tx(
                    move |s: &mut AppState, tx: &mut Tx| {
                        s.decks_ui.menu = None;
                        export_deck(s, menu.id, tx);
                    },
                ))
                .item(kit::MenuItem::new("Remove").danger(true).on_select_tx(
                    move |s: &mut AppState, _tx: &mut Tx| {
                        s.decks_ui.menu = None;
                        if let Some(deck) =
                            s.decks.iter().find(|deck| deck.id == menu.id)
                        {
                            s.confirmation = Some(Confirmation::RemoveDeck {
                                id: menu.id,
                                name: deck.name.clone(),
                            });
                        }
                    },
                ));
            if let Some(point) = menu.at {
                builder = builder.at(point.x, point.y);
            }
            let _ = builder.build(kit, layer);
        }
        if self.create_open {
            dialog(
                state,
                kit,
                layer,
                "decks-create",
                "Create deck",
                &self.create_edit,
                self.create_error.as_deref(),
                "Create deck",
                |s: &mut AppState| &mut s.decks_ui.create_edit,
                |s: &mut AppState, tx: &mut Tx| submit_create(s, tx),
                |s: &mut AppState| s.decks_ui.create_open = false,
            );
        }
        if let Some(id) = self.rename {
            dialog(
                state,
                kit,
                layer,
                "decks-rename",
                "Rename deck",
                &self.rename_edit,
                None,
                "Save",
                |s: &mut AppState| &mut s.decks_ui.rename_edit,
                move |s: &mut AppState, tx: &mut Tx| submit_rename(s, id, tx),
                |s: &mut AppState| s.decks_ui.rename = None,
            );
        }
    }

    fn header(&self, style: Style, compact: bool) -> El {
        let colors = style.colors;
        let title = components::page_title("Decks", colors.text);
        let search = components::search_shell(colors, 0.0)
            .child(components::icon(&icons::DECK_SEARCH, 18.0, colors.subtext))
            .child(
                rune::text_input(&self.search, theme::text_style(15.0, 400.0))
                    .key("decks-search")
                    .label("Search decks")
                    .single_line()
                    .grow(1.0)
                    .min_w(0.0)
                    .color(colors.text)
                    .placeholder(
                        "Search decks",
                        theme::placeholder_color(style.theme),
                    )
                    .caret(colors.text, theme::alpha(colors.mauve, 0.3))
                    .focus_ring(2.0, 2.0, colors.mauve)
                    .on_edit(|s: &mut AppState| &mut s.decks_ui.search)
                    .on_input_change(|s: &mut AppState, _| {
                        s.decks_ui.invalidate()
                    }),
            )
            .child(components::keycap(colors, false, "/"));
        let search = if compact {
            search.w_full().max_w(320.0)
        } else {
            search.w(320.0)
        };
        let import = toolbar_button(
            style,
            &icons::DECK_UPLOAD,
            "Import deck",
            "decks-import",
            import_deck,
        );
        let create = toolbar_button(
            style,
            &icons::DECK_PLUS,
            "Create deck",
            "decks-create-button",
            |state: &mut AppState, _tx: &mut Tx| {
                open_create(state);
            },
        );
        let actions = row()
            .flex_wrap()
            .items_center()
            .gap(theme::SPACE_RELATED)
            .min_w(0.0);
        let actions = if compact {
            actions.w_full().justify_start()
        } else {
            actions.justify_end()
        };
        row()
            .w_full()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(theme::SPACE_BLOCK)
            .child(title)
            .child(actions.child(search).child(import).child(create))
    }

    fn summary(
        &self,
        state: &AppState,
        style: Style,
        compact: bool,
        width: f32,
    ) -> El {
        let colors = style.colors;
        let due = due_total(self.totals);
        let big_size = if compact { 56.0 } else { 72.0 };
        let big = col().mt(8.0).child(
            text(due.to_string())
                .font(theme::text_style(big_size, 700.0).lh(big_size))
                .color(colors.mauve),
        );
        let due_label = text("De today")
            .font(theme::text_style(15.0, 400.0))
            .color(colors.subtext);
        let due_label = if compact {
            due_label.wrap().max_w(110.0)
        } else {
            due_label
        };
        let study_all = components::interaction(
            components::tone_shades(ButtonTone::Primary, style),
            row()
                .key("decks-study-all")
                .h(56.0)
                .items_center()
                .justify_center()
                .gap(theme::SPACE_GROUP)
                .px(29.0)
                .radius(28.0)
                .fill(colors.mauve)
                .font(theme::text_style(16.0, 600.0))
                .color(colors.crust)
                .cursor(rune::Cursor::Pointer)
                .child(components::icon(&icons::DECK_PLAY, 18.0, colors.crust))
                .child({
                    let label = text("Study")
                        .font(theme::text_style(16.0, 600.0))
                        .color(colors.crust);
                    if compact {
                        label.wrap().max_w(40.0)
                    } else {
                        label
                    }
                }),
        )
        .border(1.0, colors.mauve)
        .focus_ring(2.0, 2.0, colors.mauve)
        .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
            study(state, None, tx)
        });
        let queues = row()
            .w_full()
            .gap(theme::SPACE_BLOCK)
            .pt(21.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface1)
            .child(queue_stat(
                colors,
                "New",
                self.totals.new_cards,
                colors.blue,
            ))
            .child(queue_stat(
                colors,
                "Learning",
                self.totals.learning_cards,
                colors.red,
            ))
            .child(queue_stat(
                colors,
                "Review",
                self.totals.review_cards,
                colors.green,
            ));
        let due_panel = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(theme::SPACE_SECTION)
            .padding(25.0)
            .radius(theme::PANEL_RADIUS)
            .fill(colors.surface0)
            .border(1.0, colors.surface0)
            .child(
                row()
                    .w_full()
                    .items_end()
                    .justify_between()
                    .gap(theme::SPACE_BLOCK)
                    .child(col().child(due_label).child(big))
                    .child(study_all),
            )
            .child(queues);
        let forecast_panel = self.forecast_panel(state);
        if compact {
            col()
                .w_full()
                .gap(theme::SPACE_SECTION)
                .child(due_panel)
                .child(forecast_panel.w_full())
        } else {
            row()
                .w_full()
                .gap(theme::SPACE_SECTION)
                .items_stretch()
                .child(due_panel)
                .child(forecast_panel.w(width.min(380.0)))
        }
    }

    fn forecast_panel(&self, state: &AppState) -> El {
        let colors = state.colors();
        let total = self
            .forecast
            .iter()
            .fold(0usize, |sum, count| sum.saturating_add(*count));
        let mut bars = row().w_full().h(168.0).items_end().gap(10.0);
        for (index, count) in self.forecast.iter().enumerate() {
            let day = self
                .today
                .saturating_add(i64::try_from(index).unwrap_or(i64::MAX));
            let absolute =
                self.collection_start.div_euclid(86_400).saturating_add(day);
            let weekday =
                usize::try_from(absolute.saturating_add(4).rem_euclid(7))
                    .ok()
                    .and_then(|index| WEEKDAYS.get(index))
                    .copied()
                    .unwrap_or("Sun");
            bars = bars.child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .items_center()
                    .justify_end()
                    .gap(6.0)
                    .child(
                        text(count.to_string())
                            .font(theme::text_style(12.0, 600.0))
                            .color(colors.text),
                    )
                    .child(
                        el().w_full()
                            .h(forecast_height(*count))
                            .radius(6.0)
                            .fill(colors.mauve),
                    )
                    .child(
                        text(weekday)
                            .font(theme::text_style(12.0, 400.0))
                            .color(if index == 0 {
                                colors.mauve
                            } else {
                                colors.subtext
                            }),
                    ),
            );
        }
        col()
            .padding(25.0)
            .radius(theme::PANEL_RADIUS)
            .fill(colors.base)
            .border(1.0, colors.surface0)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        text("Next 7 days")
                            .font(theme::text_style(18.0, 600.0))
                            .color(colors.text),
                    )
                    .child(
                        row()
                            .px(12.0)
                            .py(4.0)
                            .radius(12.0)
                            .fill(colors.surface0)
                            .child(
                                text(format!("{total} due"))
                                    .font(theme::text_style(13.0, 600.0))
                                    .color(colors.mauve),
                            ),
                    ),
            )
            .child(if self.forecast.is_empty() {
                row()
                    .h(168.0)
                    .mt(20.0)
                    .items_center()
                    .justify_center()
                    .child(
                        text("7-day forecast unavailable")
                            .font(theme::text_style(12.0, 400.0))
                            .color(colors.overlay),
                    )
            } else {
                bars.mt(20.0)
            })
    }

    fn table(&self, state: &AppState, style: Style, compact: bool) -> El {
        let colors = style.colors;
        self.sync_rows(state);
        let count = self.rows.borrow().len();
        if count == 0 {
            return empty(state, style);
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
        let mut table = col()
            .key("decks-table")
            .w_full()
            .radius(theme::PANEL_RADIUS)
            .fill(colors.base)
            .border(1.0, colors.surface0)
            .padding(1.0)
            .clip_rounded(theme::PANEL_RADIUS)
            .child(header);
        if count <= EAGER_DECK_ROWS {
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
        table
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
    let selected = deck_row.id.is_some_and(|id| state.selected == Some(id));
    let row_id = deck_row.id;
    let fill = row_fill(state, deck_row, colors);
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
                        });
                    }
                },
            ),
    )
    .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface0);
    if depth > 0 {
        line = line.child(
            el().pin(Some(34.0), Some(0.0), None, Some(0.0))
                .w(2.0)
                .fill(colors.surface0),
        );
    }
    line = line.child(name_cell(style, deck_row, columns));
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
    let line =
        line.child(row_actions(state.decks_ui.menu, style, deck_row, columns));
    if selected {
        line.child(
            el().absolute(0.0, 0.0)
                .w(2.0)
                .h(if depth == 0 { 68.0 } else { 56.0 })
                .fill(colors.mauve)
                .a11y_hidden(),
        )
    } else {
        line
    }
}

fn open_create(state: &mut AppState) {
    state.decks_ui.create_open = true;
    state.decks_ui.create_edit = TextEdit::new("");
    state.decks_ui.create_error = None;
}

fn name_cell(style: Style, deck_row: &DeckRow, columns: Columns) -> El {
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
    } else if depth == 0 {
        name = name.child(el().w(44.0));
    }
    let label = text(&deck_row.name)
        .font(theme::text_style(
            15.0,
            if depth == 0 { 600.0 } else { 500.0 },
        ))
        .color(colors.text)
        .truncate();
    let meta = || {
        text(&deck_row.meta)
            .font(theme::text_style(13.0, 400.0))
            .color(colors.subtext)
            .truncate()
            .min_w(0.0)
    };
    let label = if depth > 0 && deck_row.has_children {
        row()
            .items_center()
            .gap(theme::SPACE_GROUP)
            .min_w(0.0)
            .w_full()
            .child(label.clone().min_w(0.0))
            .child(meta())
    } else {
        row().items_center().min_w(0.0).w_full().child(label)
    };
    if depth == 0 {
        name.child(components::icon_tile(
            deck_hue(&deck_row.path, colors),
            if deck_row.has_children {
                &icons::DECK_LAYERS
            } else {
                &icons::DECK_BOOK
            },
        ))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(label)
                .child(meta()),
        )
    } else {
        name.child(label)
    }
}

fn row_fill(
    state: &AppState,
    deck_row: &DeckRow,
    colors: theme::Palette,
) -> rune::Color {
    let selected = deck_row.id.is_some_and(|id| state.selected == Some(id));
    let depth = deck_row.depth;
    if selected {
        colors.surface0
    } else if depth > 0 {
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
    let has_due = due_total(deck_row.stats) > 0;
    let mut actions = row()
        .w(columns.action)
        .items_center()
        .justify_end()
        .gap(theme::SPACE_INLINE);
    if let Some(id) = deck_row.id {
        if has_due {
            actions = actions.child(
                components::interaction(
                    components::tone_shades(ButtonTone::Primary, style),
                    row()
                        .key(format!("decks-study-{}", deck_row.path))
                        .h(44.0)
                        .items_center()
                        .justify_center()
                        .px(19.0)
                        .radius(12.0)
                        .fill(colors.mauve)
                        .font(theme::text_style(14.0, 600.0))
                        .color(colors.crust)
                        .cursor(rune::Cursor::Pointer)
                        .child(
                            text("Study")
                                .font(theme::text_style(14.0, 600.0))
                                .color(colors.crust),
                        ),
                )
                .border(1.0, colors.mauve)
                .focus_ring(2.0, 2.0, colors.mauve)
                .on_press_tx(
                    move |state: &mut AppState, tx: &mut Tx| {
                        study(state, Some(id), tx)
                    },
                ),
            );
        }
        let is_open = menu.is_some_and(|menu| menu.id == id);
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
                    state.decks_ui.menu = Some(MenuState { id, at });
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
                action: theme::ACTION_COLUMN_WIDTH + 48.0,
            }
        }
    }
}

fn toolbar_button(
    style: Style,
    glyph: &'static rune::Icon,
    label: &'static str,
    key: &'static str,
    handler: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let colors = style.colors;
    let shades = components::tone_shades(ButtonTone::Neutral, style);
    components::pressable(
        shades,
        row()
            .key(key)
            .h(44.0)
            .items_center()
            .justify_center()
            .gap(theme::SPACE_GROUP)
            .px(19.0)
            .radius(12.0)
            .fill(shades.fill)
            .font(theme::text_style(14.0, 500.0))
            .color(colors.text)
            .child(components::icon(glyph, 18.0, colors.text))
            .child(
                text(label)
                    .font(theme::text_style(14.0, 500.0))
                    .color(colors.text),
            )
            .on_press_tx(handler),
    )
    .border(1.0, colors.surface0)
}

fn queue_stat(
    colors: theme::Palette,
    label: &'static str,
    value: usize,
    color: rune::Color,
) -> El {
    col()
        .grow(1.0)
        .gap(theme::SPACE_INLINE)
        .child(
            row()
                .items_center()
                .gap(theme::SPACE_GROUP)
                .child(el().size(8.0, 8.0).radius(4.0).fill(color))
                .child(
                    text(label)
                        .font(theme::text_style(14.0, 400.0))
                        .color(colors.subtext),
                ),
        )
        .child(
            text(value.to_string())
                .font(theme::text_style(24.0, 700.0))
                .color(colors.text),
        )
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

fn dialog<F, C, S>(
    state: &AppState,
    kit: &kit::Kit,
    layer: &mut Vec<El>,
    key: &'static str,
    title: &'static str,
    edit: &TextEdit,
    error: Option<&str>,
    submit_label: &'static str,
    access: F,
    submit: C,
    close: S,
) where
    F: for<'a> Fn(&'a mut AppState) -> &'a mut TextEdit + 'static,
    C: Fn(&mut AppState, &mut Tx) + 'static,
    S: Fn(&mut AppState) + Clone + 'static,
{
    let on_close = close.clone();
    let mut body = col()
        .w_full()
        .padding(crate::theme::SPACE_SECTION)
        .pt(0.0)
        .gap(crate::theme::SPACE_BLOCK)
        .child(
            kit::Field::new()
                .label("Name")
                .control(
                    kit::TextInput::new(edit)
                        .label("Deck name")
                        .placeholder("Deck name")
                        .width(None)
                        .on_edit(access)
                        .build(kit),
                )
                .build(kit),
        );
    if let Some(error) = error {
        body = body.child(
            text(error)
                .font(theme::text_style(12.0, 400.0))
                .color(state.colors().red),
        );
    }
    let commit_key = format!("{key}-submit");
    let cancel_key = format!("{key}-cancel");
    let commit = submit;
    let cancel = close.clone();
    body = body.child(
        row()
            .w_full()
            .justify_end()
            .gap(crate::theme::SPACE_RELATED)
            .child(
                components::button(
                    state_colors(state),
                    ButtonTone::Neutral,
                    "Cancel",
                )
                .key(cancel_key)
                .on_press_tx(
                    move |state: &mut AppState, _tx: &mut Tx| cancel(state),
                ),
            )
            .child(
                components::button(
                    state_colors(state),
                    ButtonTone::Primary,
                    submit_label,
                )
                .key(commit_key)
                .on_press_tx(
                    move |state: &mut AppState, tx: &mut Tx| commit(state, tx),
                ),
            ),
    );
    kit::Dialog::new(key, title)
        .width(420.0)
        .fit()
        .open(true)
        .on_close(on_close)
        .child(body)
        .build(kit, layer);
}

fn state_colors(state: &AppState) -> Style {
    Style::new(state.colors(), state.theme())
}

fn start_rename(state: &mut AppState, id: Id) {
    if let Some(deck) = state.decks.iter().find(|deck| deck.id == id) {
        state.decks_ui.rename = Some(id);
        state.decks_ui.rename_edit = TextEdit::new(deck.name.clone());
    }
}

fn submit_create(state: &mut AppState, _tx: &mut Tx) {
    let name = state.decks_ui.create_edit.text.trim().to_owned();
    if name.is_empty() {
        state.decks_ui.create_error =
            Some(String::from("Deck name cannot be empty"));
        return;
    }
    match state.store.create_deck(&name) {
        Ok(deck) => {
            for (index, _) in deck.name.match_indices("::") {
                if let Some(prefix) = deck.name.get(..index) {
                    let _ = state.expanded.insert(prefix.to_owned());
                }
            }
            state.decks_ui.create_edit = TextEdit::new("");
            state.decks_ui.create_error = None;
            state.decks_ui.create_open = false;
            state.reload_collection();
            refresh(state);
            state.selected = Some(deck.id);
            state.add.deck_id = Some(deck.id);
            state.toast(ToastKind::Success, "Deck created");
            state.persist_ui();
        }
        Err(error) => {
            state.clear_toast_if(None);
            state.decks_ui.create_error =
                Some(format!("Could not create deck: {error}"));
        }
    }
}

fn submit_rename(state: &mut AppState, id: Id, _tx: &mut Tx) {
    let name = state.decks_ui.rename_edit.text.trim().to_owned();
    if name.is_empty() {
        state.toast(ToastKind::Error, "Deck name cannot be empty");
        return;
    }
    let old = state
        .decks
        .iter()
        .find(|deck| deck.id == id)
        .map(|deck| deck.name.clone());
    match state.store.rename_deck(id, &name) {
        Ok(_) => {
            state.decks_ui.rename = None;
            if let Some(old) = old {
                rename_expanded_paths(state, &old, &name);
            }
            state.reload_collection();
            refresh(state);
            state.toast(ToastKind::Success, "Deck renamed");
            state.persist_ui();
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not rename deck: {error}"),
            );
        }
    }
}

fn rename_expanded_paths(state: &mut AppState, old: &str, new: &str) {
    if old == new {
        return;
    }
    let prefix = format!("{old}::");
    let mut renamed = HashSet::with_capacity(state.expanded.len());
    for path in state.expanded.drain() {
        if path == old {
            let _ = renamed.insert(new.to_owned());
        } else if let Some(rest) = path.strip_prefix(&prefix) {
            let _ = renamed.insert(format!("{new}::{rest}"));
        } else {
            let _ = renamed.insert(path);
        }
    }
    state.expanded = renamed;
}

/// Removes a deck after its confirmation and refreshes the screen.
pub fn remove_deck(state: &mut AppState, id: Id, _tx: &mut Tx) {
    match state.store.remove_deck(id) {
        Ok(()) => {
            state.confirmation = None;
            state.toast(ToastKind::Success, "Deck removed");
            state.reload_collection();
            refresh(state);
            if state.selected == Some(id) {
                state.selected = None;
            }
            state.persist_ui();
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not remove deck: {error}"),
            );
        }
    }
}

fn run_archive(job: ArchiveJob) -> ArchiveResult {
    match job {
        ArchiveJob::Import {
            path,
            collection,
            media_dir,
            name,
        } => {
            let result = ranki_format::import_apkg_with_options(
                &path,
                &collection,
                &media_dir,
                ranki_format::ImportOptions::default(),
            )
            .map(|report| {
                format!(
                    "Imported {} notes, {} cards, {} media from {name}",
                    report.notes, report.cards, report.media
                )
            })
            .map_err(|error| error.to_string());
            ArchiveResult::Import { name, result }
        }
        ArchiveJob::Export {
            path,
            collection,
            media_dir,
            name,
            id,
        } => {
            let result = ranki_format::export_deck_apkg(
                &collection,
                &media_dir,
                &path,
                id,
            )
            .map(|()| format!("Exported {name} to {}", path.display()))
            .map_err(|error| format!("Could not export {name}: {error}"));
            ArchiveResult::Export { result }
        }
    }
}

fn spawn_archive(state: &mut AppState, job: ArchiveJob) {
    let is_import = matches!(&job, ArchiveJob::Import { .. });
    let slot = Arc::clone(&state.decks_ui.job_result);
    let spawned = thread::Builder::new()
        .name(String::from("ranki-apkg"))
        .spawn(move || {
            let result = run_archive(job);
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
        });
    if let Err(error) = spawned {
        if is_import {
            state.import_running = false;
        }
        state.toast(
            ToastKind::Error,
            format!("Could not start package job: {error}"),
        );
    }
}

fn export_deck(state: &mut AppState, id: Id, tx: &mut Tx) {
    let Some(deck) = state.decks.iter().find(|deck| deck.id == id).cloned()
    else {
        return;
    };
    let name = deck.name.clone();
    state.toast(ToastKind::Success, format!("Exporting {name}..."));
    let collection = state.options.paths.collection.clone();
    let media_dir = state.options.paths.media_dir.clone();
    let directory = collection
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let options = FileDialogOptions {
        title: String::from("Export deck"),
        directory: Some(directory),
        file_name: Some(export_file_name(&name)),
        ..FileDialogOptions::default()
    };
    tx.save_file(options, move |state: &mut AppState, result, _tx| {
        let path = match result {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(error) => {
                state.toast(
                    ToastKind::Error,
                    format!("Could not choose export path: {error}"),
                );
                return;
            }
        };
        spawn_archive(
            state,
            ArchiveJob::Export {
                path,
                collection,
                media_dir,
                name,
                id,
            },
        );
    });
}

fn export_file_name(deck_name: &str) -> String {
    let safe = deck_name
        .trim()
        .replace("::", " - ")
        .chars()
        .map(|character| {
            if character.is_alphanumeric()
                || matches!(character, ' ' | '-' | '_' | '.')
            {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    let stem = safe
        .trim_matches(|character| matches!(character, '.' | ' ' | '-' | '_'));
    if stem.is_empty() {
        String::from("deck.apkg")
    } else {
        format!("{stem}.apkg")
    }
}

fn import_deck(state: &mut AppState, tx: &mut Tx) {
    if state.import_running {
        state.toast(
            ToastKind::Error,
            "An import is already running. Wait for it to finish.",
        );
        return;
    }
    let seq = state.set_toast(ToastKind::Success, "Importing package...");
    let options = FileDialogOptions {
        title: String::from("Import deck"),
        ..FileDialogOptions::default()
    }
    .filter("Anki package", &["apkg", "colpkg"]);
    tx.pick_file(options, move |state: &mut AppState, result, _tx| {
        let handle = match result {
            Ok(Some(handle)) => handle,
            Ok(None) => {
                if state.toast_seq == seq {
                    state.clear_toast_if(None);
                }
                return;
            }
            Err(error) => {
                state.toast(
                    ToastKind::Error,
                    format!("Could not choose package: {error}"),
                );
                return;
            }
        };
        let Some(path) = handle.path().map(Path::to_path_buf) else {
            state.toast(
                ToastKind::Error,
                "Could not choose package: no local path",
            );
            return;
        };
        if !is_anki_package(&path) {
            state.toast(
                ToastKind::Error,
                format!("Not an Anki package: {}", path.display()),
            );
            return;
        }
        if state.import_running {
            state.toast(
                ToastKind::Error,
                "An import is already running. Wait for it to finish.",
            );
            return;
        }
        let name = path.display().to_string();
        let collection = state.options.paths.collection.clone();
        let media_dir = state.options.paths.media_dir.clone();
        state.import_running = true;
        state.toast(ToastKind::Success, format!("Importing {name}..."));
        spawn_archive(
            state,
            ArchiveJob::Import {
                path,
                collection,
                media_dir,
                name,
            },
        );
    });
}

fn is_anki_package(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("apkg")
                || extension.eq_ignore_ascii_case("colpkg")
        })
}

fn toggle_deck(state: &mut AppState, path: String) {
    if !state.expanded.remove(&path) {
        let _ = state.expanded.insert(path);
    }
    state.decks_ui.menu = None;
    state.decks_ui.invalidate();
    state.persist_ui();
}

fn study(state: &mut AppState, id: Option<Id>, tx: &mut Tx) {
    state.decks_ui.menu = None;
    crate::review::start(state, id, tx);
}

/// Routes a deck action.
pub fn handle(state: &mut AppState, action: UiAction, tx: &mut Tx) {
    match action {
        UiAction::CreateDeck => {
            open_create(state);
        }
        UiAction::FocusDeckSearch => {
            tx.focus("decks-search", true);
        }
        UiAction::NextDeck => {
            let current = state.selected;
            let next =
                state.decks.iter().enumerate().find_map(|(index, deck)| {
                    if Some(deck.id) != current
                        && due_total(
                            state
                                .decks_ui
                                .stats
                                .get(index)
                                .copied()
                                .unwrap_or_default(),
                        ) > 0
                    {
                        Some(deck.id)
                    } else {
                        None
                    }
                });
            if let Some(id) = next {
                state.selected = Some(id);
                state.persist_ui();
            }
        }
        UiAction::Reload => {
            state.reload_collection();
            refresh(state);
        }
        _ => {}
    }
}

fn build_rows(
    decks: &[Deck],
    stats: &[DeckStats],
    expanded: &HashSet<String>,
) -> Vec<DeckRow> {
    let mut tree = collect_nodes(decks, stats);
    roll_up_totals(&mut tree.nodes, &tree.positions);
    flatten_rows(&tree, expanded)
}

fn collect_nodes<'a>(decks: &'a [Deck], stats: &[DeckStats]) -> DeckTree<'a> {
    let mut nodes = Vec::<Node>::new();
    let mut positions = HashMap::<String, usize>::new();
    for (deck, stat) in decks.iter().zip(stats.iter()) {
        if deck.name.is_empty() {
            continue;
        }
        let mut prefix_end = 0usize;
        let mut segments = deck.name.split("::").peekable();
        while let Some(segment) = segments.next() {
            if prefix_end > 0 {
                prefix_end = prefix_end.saturating_add(2);
            }
            prefix_end = prefix_end.saturating_add(segment.len());
            let Some(prefix) = deck.name.get(..prefix_end) else {
                break;
            };
            let leaf = segments.peek().is_none();
            match positions.get(prefix).copied() {
                Some(position) if leaf => {
                    if let Some(node) = nodes.get_mut(position)
                        && node.deck.is_none()
                    {
                        node.deck = Some(deck);
                        node.own = *stat;
                    }
                }
                Some(_) => {}
                None => {
                    let position = nodes.len();
                    nodes.push(Node {
                        path: prefix.to_owned(),
                        deck: leaf.then_some(deck),
                        own: if leaf { *stat } else { DeckStats::default() },
                        total: DeckStats::default(),
                    });
                    let _ = positions.insert(prefix.to_owned(), position);
                }
            }
        }
    }
    nodes.sort_by(|left, right| left.path.cmp(&right.path));
    positions.clear();
    for (position, node) in nodes.iter().enumerate() {
        let _ = positions.insert(node.path.clone(), position);
    }
    let mut children = vec![Vec::<usize>::new(); nodes.len()];
    let mut roots = Vec::new();
    for (position, node) in nodes.iter().enumerate() {
        let parent = node
            .path
            .rsplit_once("::")
            .and_then(|(parent, _)| positions.get(parent).copied());
        match parent.and_then(|parent| children.get_mut(parent)) {
            Some(list) => list.push(position),
            None => roots.push(position),
        }
    }
    DeckTree {
        nodes,
        positions,
        children,
        roots,
    }
}

struct DeckTree<'a> {
    nodes: Vec<Node<'a>>,
    positions: HashMap<String, usize>,
    children: Vec<Vec<usize>>,
    roots: Vec<usize>,
}

fn roll_up_totals(nodes: &mut [Node<'_>], positions: &HashMap<String, usize>) {
    for position in (0..nodes.len()).rev() {
        let total = nodes.get(position).map_or(DeckStats::default(), |node| {
            if node.deck.is_some() {
                node.own
            } else {
                node.total
            }
        });
        if let Some(node) = nodes.get_mut(position) {
            node.total = total;
        }
        let parent = nodes
            .get(position)
            .and_then(|node| node.path.rsplit_once("::"))
            .and_then(|(parent, _)| positions.get(parent).copied());
        if let Some(node) = parent.and_then(|parent| nodes.get_mut(parent)) {
            add_stats(&mut node.total, total);
        }
    }
}

fn flatten_rows(
    tree: &DeckTree<'_>,
    expanded: &HashSet<String>,
) -> Vec<DeckRow> {
    let mut rows = Vec::new();
    let mut stack = tree
        .roots
        .iter()
        .rev()
        .map(|position| (*position, 0usize))
        .collect::<Vec<_>>();
    while let Some((position, depth)) = stack.pop() {
        let Some(node) = tree.nodes.get(position) else {
            continue;
        };
        let has_children = tree
            .children
            .get(position)
            .is_some_and(|list| !list.is_empty());
        let name = node
            .path
            .rsplit("::")
            .next()
            .unwrap_or(&node.path)
            .to_owned();
        let child_count = tree.children.get(position).map_or(0, Vec::len);
        rows.push(DeckRow {
            id: node.deck.map(|deck| deck.id),
            path: node.path.clone(),
            name,
            depth,
            stats: node.total,
            has_children,
            expanded: expanded.contains(&node.path),
            meta: deck_meta(child_count, node.total.total_cards),
        });
        if expanded.contains(&node.path)
            && let Some(list) = tree.children.get(position)
        {
            for child in list.iter().rev() {
                stack.push((*child, depth.saturating_add(1)));
            }
        }
    }
    rows
}

struct Node<'a> {
    path: String,
    deck: Option<&'a Deck>,
    own: DeckStats,
    total: DeckStats,
}

fn deck_meta(children: usize, cards: usize) -> String {
    let cards_label = if cards == 1 {
        String::from("1 card")
    } else {
        format!("{cards} cards")
    };
    if children == 0 {
        return cards_label;
    }
    let subdecks = if children == 1 {
        String::from("1 subdeck")
    } else {
        format!("{children} subdecks")
    };
    format!("{subdecks}, {cards_label}")
}

fn add_stats(total: &mut DeckStats, value: DeckStats) {
    total.new_cards = total.new_cards.saturating_add(value.new_cards);
    total.learning_cards =
        total.learning_cards.saturating_add(value.learning_cards);
    total.review_cards = total.review_cards.saturating_add(value.review_cards);
    total.total_cards = total.total_cards.saturating_add(value.total_cards);
}

const fn due_total(stats: DeckStats) -> usize {
    stats
        .new_cards
        .saturating_add(stats.learning_cards)
        .saturating_add(stats.review_cards)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "forecast bar heights fit in f32"
)]
fn forecast_height(count: usize) -> f32 {
    count.saturating_mul(6).min(126) as f32
}

fn contains_lowercase(haystack: &str, needle_lower: &str) -> bool {
    haystack.to_lowercase().contains(needle_lower)
}

fn unix_now() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    )
    .unwrap_or(i64::MAX)
}

fn deck_hue(path: &str, colors: theme::Palette) -> rune::Color {
    let fingerprint = path
        .bytes()
        .fold(0usize, |sum, byte| sum.wrapping_add(usize::from(byte)));
    match fingerprint % 3 {
        0 => colors.mauve,
        1 => colors.teal,
        _ => colors.peach,
    }
}

#[cfg(test)]
mod tests {
    use ranki_model::DeckStats;
    use rune::{Cx, El, Env, Runtime, el, row};

    use crate::theme;

    use super::{Columns, DeckRow, deck_meta, name_cell};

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
            .child(name_cell(style, &deck, Columns::for_width(true)))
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

    #[test]
    fn deck_meta_separates_facts_with_a_comma() {
        assert_eq!(deck_meta(7, 166), "7 subdecks, 166 cards");
        assert_eq!(deck_meta(1, 1), "1 subdeck, 1 card");
        assert_eq!(deck_meta(0, 2), "2 cards");
    }
}
