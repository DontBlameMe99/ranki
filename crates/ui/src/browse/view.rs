//! Browse layout: the page shell, search header, table, and card menu.

use std::borrow::Cow;

use ranki_model::Id;
use rune::{
    Align, Cx, El, GrowthSpec, ScrollSpec, TextStyle, Tx, col, el, row,
    text_input,
};
use rune_kit::{self as kit, ScrollBar};

use crate::{
    add_card,
    app::{Confirmation, State as AppState},
    browse::icons::SEARCH,
    components,
    icons::{PENCIL, TRASH},
    theme::{self, Style},
};

use super::{
    MIN_WIDE_TABLE_WIDTH,
    actions::{navigation_keys, shortcut_keys},
    collapse::collapse_offsets,
    data::{BrowseEntry, load_visible_rows},
    metrics::{
        FIELD_BORDER, FIELD_PAD_X, GRID_GAP, HEADER_GAP,
        MOBILE_PREVIEW_MIN_HEIGHT, PAGE_GAP, PAGE_MAX_WIDTH,
        PAGE_PAD_BOTTOM_DESKTOP, PAGE_PAD_BOTTOM_MOBILE, PAGE_PAD_TOP_DESKTOP,
        PAGE_PAD_TOP_MOBILE, PAGE_PAD_X_DESKTOP, PAGE_PAD_X_MOBILE,
        PREVIEW_WIDTH, ROW_MIN_HEIGHT, SEARCH_HEIGHT, SEARCH_ICON_X,
        SEARCH_RADIUS, SEARCH_TEXT_X, SEARCH_WIDTH, TABLE_MIN_HEIGHT,
        TITLE_SIZE, TITLE_TRACKING, columns, is_wide,
    },
    query::schedule_refresh,
    table::{card_row, empty_state, group_row, header_row},
};

fn content_width(state: &AppState, pad_x: f32) -> f32 {
    let nav_width = theme::nav_width(
        state.options.ui_state.nav_width.unwrap_or(theme::NAV_WIDTH),
    );
    (state.width
        - theme::visible_nav_width(state.width, nav_width)
        - 2.0 * pad_x)
        .max(0.0)
}

impl super::State {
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
            .focusable(true)
            .on_key(shortcut_keys)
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
            .focus_within_ring(1.0, -1.0, colors.mauve)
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
                                app.browse.selected.contains(id),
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
        let mut card_menu =
            kit::Menu::new(format!("browse-card-menu-{}", menu.id))
                .label("Card actions")
                .open(true)
                .at(menu.at.x, menu.at.y);
        if menu.ids.len() == 1 {
            card_menu =
                card_menu.item(edit_item(menu.id, menu.note_id)).separator();
        }
        let _ = card_menu
            .item(remove_item(menu.ids.clone(), menu.front.clone()))
            .on_close(|state: &mut AppState| state.browse.menu = None)
            .build(kit, layer);
    }
}

fn edit_item(id: Id, note_id: Id) -> kit::MenuItem {
    kit::MenuItem::new("Edit")
        .key("browse-edit")
        .icon(&PENCIL)
        .on_select_tx(move |state: &mut AppState, tx: &mut Tx| {
            state.browse.menu = None;
            add_card::edit_note(state, id, note_id, tx);
        })
}

fn remove_item(ids: Vec<Id>, front: String) -> kit::MenuItem {
    let label = if ids.len() > 1 {
        format!("Remove {} cards", ids.len())
    } else {
        String::from("Remove")
    };
    kit::MenuItem::new(label)
        .key("browse-remove")
        .icon(&TRASH)
        .danger(true)
        .on_select_tx(move |state: &mut AppState, _tx: &mut Tx| {
            state.browse.menu = None;
            state.confirmation = Some(Confirmation::RemoveCards {
                ids: ids.clone(),
                front: front.clone(),
            });
        })
}
