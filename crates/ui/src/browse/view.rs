//! Browse layout: the page shell, search header, table, and the menu and
//! prompts that act on the selection.

use std::borrow::Cow;

use ranki_model::Id;
use rune::{
    Align, Cx, El, GrowthSpec, Key, KeyEvent, ScrollSpec, TextStyle, Tx, col,
    el, row, text_input,
};
use rune_kit::{self as kit, Dialog, ScrollBar};

use crate::{
    app::{Confirmation, State as AppState},
    browse::icons::SEARCH,
    components::{self, ButtonTone},
    icons::{BURY, DECK_BOOK, PAUSE, PENCIL, PLAY, TAG_THIN, TRASH, UNBURY},
    theme::{self, Style},
};

use super::{
    MIN_WIDE_TABLE_WIDTH, Prompt,
    actions::{
        bury_cards, edit_card, edit_tags, move_cards, navigation_keys,
        shortcut_keys, suspend_cards,
    },
    collapse::collapse_offsets,
    data::{BrowseEntry, load_visible_rows},
    metrics::{
        FIELD_BORDER, FIELD_PAD_X, GRID_GAP, HEADER_GAP,
        MOBILE_PREVIEW_MAX_RATIO, MOBILE_PREVIEW_MIN_HEIGHT, PAGE_GAP,
        PAGE_MAX_WIDTH, PAGE_PAD_BOTTOM_DESKTOP, PAGE_PAD_BOTTOM_MOBILE,
        PAGE_PAD_TOP_DESKTOP, PAGE_PAD_TOP_MOBILE, PAGE_PAD_X_DESKTOP,
        PAGE_PAD_X_MOBILE, PREVIEW_WIDTH, ROW_MIN_HEIGHT, SEARCH_HEIGHT,
        SEARCH_ICON_X, SEARCH_RADIUS, SEARCH_TEXT_X, SEARCH_WIDTH,
        TABLE_MIN_HEIGHT, TITLE_SIZE, TITLE_TRACKING, columns, is_wide,
    },
    query::schedule_refresh,
    table::{card_row, empty_state, group_row, header_row},
};

/// How far a control that cannot act right now fades.
const DISABLED_ALPHA: f32 = 0.45;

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
        clippy::needless_pass_by_ref_mut,
        reason = "the shell builds header, table, preview, and responsive body, and the module contract passes the view context"
    )]
    pub fn view(&self, state: &AppState, cx: &mut Cx<AppState>) -> El {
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
        // The band the shell keeps visible, not the window: the status bar and
        // the keyboard take their height out of it, and the table and the
        // preview sit inside what is left.
        let height =
            (state.height - cx.keyboard_inset() - cx.safe_area()[0]).max(0.0);
        // Height the table and the preview share. Only phone widths carry the
        // bottom bar, so other windows keep that height.
        let nav_height = if mobile {
            theme::MOBILE_NAV_HEIGHT
        } else {
            0.0
        };
        let body_height = if wide {
            height
                - PAGE_PAD_TOP_DESKTOP
                - PAGE_PAD_BOTTOM_DESKTOP
                - header_height
                - PAGE_GAP
        } else {
            height
                - PAGE_PAD_TOP_MOBILE
                - PAGE_PAD_BOTTOM_MOBILE
                - nav_height
                - header_height
                - PAGE_GAP
        };
        // The preview takes at most a share of a narrow window, so the table
        // under it keeps most of the height and the list stays the focus.
        let preview_max = if wide {
            body_height
        } else {
            (height * MOBILE_PREVIEW_MAX_RATIO).max(MOBILE_PREVIEW_MIN_HEIGHT)
        };
        // A window too short to leave the table its minimum under that preview
        // scrolls as one page instead of squeezing both panels.
        let table_room = body_height - GRID_GAP - preview_max;
        let page_scroll = !wide && table_room < TABLE_MIN_HEIGHT;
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
        let detail = self.detail(state, wide, preview_max, field_width);
        // The stacked body fills the window and scrolls only when it cannot.
        let mut stack =
            col().w_full().grow(1.0).min_h(0.0).min_w(0.0).gap(GRID_GAP);
        if page_scroll {
            stack = stack.scroll(ScrollSpec::default());
        }
        let body = if wide {
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .min_w(0.0)
                .gap(GRID_GAP)
                .items_start()
                .child(table.h_full())
                .child(detail)
        } else {
            stack.child(table).child(detail)
        };
        let page = col()
            .w_full()
            .max_w(page_cap)
            .grow(1.0)
            .min_h(0.0)
            .min_w(0.0)
            .gap(PAGE_GAP)
            .child(header);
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
            .child(page.child(body))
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
                    "Search fields, tags, decks, note types",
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
            table = table.grow(1.0).scroll(ScrollSpec::default());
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
        state: &AppState,
        _cx: &mut Cx<AppState>,
        layer: &mut Vec<El>,
        kit: &kit::Kit,
    ) {
        self.card_menu(layer, kit);
        match &self.prompt {
            Some(Prompt::Deck { ids, choice, open }) => {
                deck_prompt(state, ids, *choice, *open, layer, kit);
            }
            Some(Prompt::Tags { remove, .. }) => {
                tag_prompt(state, *remove, layer, kit);
            }
            None => {}
        }
    }

    fn card_menu(&self, layer: &mut Vec<El>, kit: &kit::Kit) {
        let Some(menu) = &self.menu else {
            return;
        };
        let mut card_menu =
            kit::Menu::new(format!("browse-card-menu-{}", menu.id))
                .label("Card actions")
                .open(true)
                .at(menu.at.x, menu.at.y);
        let ids = menu.ids.clone();
        if ids.len() == 1 {
            card_menu = card_menu.item(edit_item(menu.id, menu.note_id));
        }
        let _ = card_menu
            .separator()
            .item(suspend_item(ids.clone(), true))
            .item(suspend_item(ids.clone(), false))
            .item(bury_item(ids.clone(), true))
            .item(bury_item(ids.clone(), false))
            .separator()
            .item(tags_item(ids.clone(), false))
            .item(tags_item(ids.clone(), true))
            .item(deck_item(ids.clone()))
            .separator()
            .item(remove_item(ids, menu.front.clone()))
            .on_close(|state: &mut AppState| state.browse.menu = None)
            .build(kit, layer);
    }
}

/// Shuts the deck dropdown, after a choice or a press outside it.
const fn close_deck_dropdown(state: &mut AppState) {
    if let Some(Prompt::Deck { open, .. }) = &mut state.browse.prompt {
        *open = false;
    }
}

/// Opens or shuts the deck dropdown, as its trigger's press does.
const fn toggle_deck_dropdown(state: &mut AppState) {
    if let Some(Prompt::Deck { open, .. }) = &mut state.browse.prompt {
        *open = !*open;
    }
}

/// The deck picker the move action opens.
#[expect(
    clippy::too_many_arguments,
    reason = "an overlay needs its state, cards, choice, open state, layer,
              and kit"
)]
fn deck_prompt(
    state: &AppState,
    ids: &[Id],
    choice: Option<Id>,
    open: bool,
    layer: &mut Vec<El>,
    kit: &kit::Kit,
) {
    let width = prompt_width(state);
    let names = state
        .decks
        .iter()
        .map(|deck| components::deck_label(&deck.name))
        .collect::<Vec<_>>();
    let current = choice
        .and_then(|id| state.decks.iter().find(|deck| deck.id == id))
        .map(|deck| components::deck_label(&deck.name));
    // The listbox opens as wide as the field it hangs under.
    let select = kit::Select::new("browse-deck-select", &names)
        .label("Deck")
        .appearance(kit::SelectAppearance::Field)
        .fill()
        .current(current.as_deref())
        .placeholder("Choose a deck")
        .open(open)
        .menu_width(width - 2.0 * theme::SPACE_SECTION)
        .on_toggle(toggle_deck_dropdown)
        .on_close(close_deck_dropdown)
        .on_choose(|state: &mut AppState, name: &str, _tx: &mut Tx| {
            let chosen = state
                .decks
                .iter()
                .find(|deck| components::deck_label(&deck.name) == name)
                .map(|deck| deck.id);
            if let Some(Prompt::Deck { choice, .. }) = &mut state.browse.prompt
            {
                *choice = chosen;
            }
            close_deck_dropdown(state);
        });
    let field = kit::Field::new()
        .label("Deck")
        .control(select.build(kit, layer))
        .build(kit);
    let body = col()
        .w_full()
        .px(theme::SPACE_SECTION)
        .pb(theme::SPACE_SECTION)
        .gap(theme::SPACE_BLOCK)
        .child(field)
        .child(deck_actions(state, ids.to_vec(), choice));
    Dialog::new("browse-deck-prompt", "Move to deck")
        .description("Choose the deck the selected cards move to.")
        .width(width)
        .fit()
        .open(true)
        .on_close(|app: &mut AppState| app.browse.prompt = None)
        .child(body)
        .build(kit, layer);
}

/// The prompt's footer: Cancel, and Move once a deck is chosen.
fn deck_actions(state: &AppState, ids: Vec<Id>, choice: Option<Id>) -> El {
    let style = Style::new(state.colors(), state.theme());
    let hints = !theme::is_mobile_width(state.width);
    let cancel = components::dialog_button(
        style,
        ButtonTone::Neutral,
        "browse-deck-cancel",
        "Cancel",
        hints.then_some("Esc"),
    )
    .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
        state.browse.prompt = None;
    });
    let button = components::dialog_button(
        style,
        ButtonTone::Primary,
        "browse-deck-move",
        "Move",
        None,
    );
    let confirm = match choice {
        Some(deck_id) => {
            button.on_press_tx(move |state: &mut AppState, _tx: &mut Tx| {
                state.browse.prompt = None;
                move_cards(state, &ids, deck_id);
            })
        }
        None => button.disabled(true).dim(DISABLED_ALPHA),
    };
    row()
        .w_full()
        .gap(theme::SPACE_GROUP)
        .justify_end()
        .child(cancel)
        .child(confirm)
}

/// The tag prompt the add and remove tag actions open.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "the prompt builds its field, chips, and actions in one place"
)]
fn tag_prompt(
    state: &AppState,
    remove: bool,
    layer: &mut Vec<El>,
    kit: &kit::Kit,
) {
    let colors = state.colors();
    let style = Style::new(colors, state.theme());
    let title = if remove { "Remove tags" } else { "Add tags" };
    let entry = col()
        .key("browse-tags-input")
        .grow(1.0)
        .min_w(components::tags::INPUT_MIN_W)
        .child(
            kit::TextInput::new(&state.browse.tag_input)
                .plain()
                .width(None)
                .text_style(theme::text_style(15.0, 400.0))
                .height(components::tags::CHIP_H)
                .placeholder("Add a tag")
                .label("Tags")
                .on_edit(|s: &mut AppState| &mut s.browse.tag_input)
                .on_change(|s: &mut AppState, _| {
                    components::tags::sync(
                        &mut s.browse.tag_input,
                        &mut s.browse.tag_chips,
                    );
                })
                .on_key(|s: &mut AppState, event: &KeyEvent, _tx: &mut Tx| {
                    tag_key(s, event)
                })
                .on_submit(move |s: &mut AppState, _tx: &mut Tx| {
                    save_tags(s, remove);
                })
                .build(kit),
        );
    let cancel = components::dialog_button(
        style,
        ButtonTone::Neutral,
        "browse-tags-cancel",
        "Cancel",
        (!theme::is_mobile_width(state.width)).then_some("Esc"),
    )
    .on_press_tx(|s: &mut AppState, _tx: &mut Tx| {
        close_tags(s);
    });
    let save = components::dialog_button(
        style,
        ButtonTone::Primary,
        "browse-tags-save",
        "Save",
        (!theme::is_mobile_width(state.width)).then_some("Enter"),
    )
    .on_press_tx(move |s: &mut AppState, _tx: &mut Tx| {
        save_tags(s, remove);
    });
    let body = col()
        .w_full()
        .padding(theme::SPACE_SECTION)
        .pt(0.0)
        .gap(theme::SPACE_SECTION)
        .child(components::tags::field(
            colors,
            &state.browse.tag_chips,
            state.browse.tag_input.focused,
            entry,
            |s: &mut AppState, index| {
                let _ = s.browse.tag_chips.remove(index);
            },
        ))
        .child(
            row()
                .w_full()
                .gap(theme::SPACE_GROUP)
                .justify_end()
                .child(cancel)
                .child(save),
        );
    Dialog::new("browse-tag-prompt", title)
        .description(
            "Separate tags with spaces. Tags belong to the note, so every \
             card it makes gets them.",
        )
        .width(prompt_width(state))
        .fit()
        .open(true)
        .on_close(|app: &mut AppState| close_tags(app))
        .child(body)
        .build(kit, layer);
}

/// A backspace past the first character drops the last chip.
#[expect(clippy::wildcard_enum_match_arm, reason = "Key is non_exhaustive")]
fn tag_key(state: &mut AppState, event: &KeyEvent) -> bool {
    match event.key {
        Key::Backspace => components::tags::pop(
            &state.browse.tag_input,
            &mut state.browse.tag_chips,
        ),
        _ => false,
    }
}

fn prompt_width(state: &AppState) -> f32 {
    (state.width - 32.0).clamp(0.0, 420.0)
}

fn close_tags(state: &mut AppState) {
    state.browse.prompt = None;
    state.browse.tag_input.clear();
    state.browse.tag_chips.clear();
}

/// Writes the tags typed into the prompt onto the selected cards' notes.
fn save_tags(state: &mut AppState, remove: bool) {
    let Some(Prompt::Tags { ids, .. }) = state.browse.prompt.clone() else {
        return;
    };
    let tags = components::tags::collected(
        &state.browse.tag_chips,
        &state.browse.tag_input,
    );
    state.browse.prompt = None;
    state.browse.tag_input.clear();
    state.browse.tag_chips.clear();
    if tags.is_empty() {
        return;
    }
    if remove {
        edit_tags(state, &ids, &[], &tags);
    } else {
        edit_tags(state, &ids, &tags, &[]);
    }
}

fn edit_item(id: Id, note_id: Id) -> kit::MenuItem {
    kit::MenuItem::new("Edit")
        .key("browse-edit")
        .icon(&PENCIL)
        .on_select_tx(move |state: &mut AppState, tx: &mut Tx| {
            edit_card(state, id, note_id, tx);
        })
}

fn suspend_item(ids: Vec<Id>, suspend: bool) -> kit::MenuItem {
    let (label, key, icon) = if suspend {
        ("Suspend", "browse-suspend", &PAUSE)
    } else {
        ("Unsuspend", "browse-unsuspend", &PLAY)
    };
    kit::MenuItem::new(label).key(key).icon(icon).on_select_tx(
        move |state: &mut AppState, _tx: &mut Tx| {
            state.browse.menu = None;
            suspend_cards(state, &ids, suspend);
        },
    )
}

fn bury_item(ids: Vec<Id>, bury: bool) -> kit::MenuItem {
    let (label, key, icon) = if bury {
        ("Bury", "browse-bury", &BURY)
    } else {
        ("Unbury", "browse-unbury", &UNBURY)
    };
    kit::MenuItem::new(label).key(key).icon(icon).on_select_tx(
        move |state: &mut AppState, _tx: &mut Tx| {
            state.browse.menu = None;
            bury_cards(state, &ids, bury);
        },
    )
}

fn tags_item(ids: Vec<Id>, remove: bool) -> kit::MenuItem {
    let (label, key) = if remove {
        ("Remove tags...", "browse-remove-tags")
    } else {
        ("Add tags...", "browse-add-tags")
    };
    kit::MenuItem::new(label)
        .key(key)
        .icon(&TAG_THIN)
        .on_select_tx(move |state: &mut AppState, tx: &mut Tx| {
            state.browse.menu = None;
            state.browse.tag_input.clear();
            state.browse.tag_chips.clear();
            state.browse.prompt = Some(Prompt::Tags {
                ids: ids.clone(),
                remove,
            });
            tx.focus("browse-tags-input", true);
        })
}

fn deck_item(ids: Vec<Id>) -> kit::MenuItem {
    kit::MenuItem::new("Move to deck...")
        .key("browse-move")
        .icon(&DECK_BOOK)
        .on_select_tx(move |state: &mut AppState, _tx: &mut Tx| {
            state.browse.menu = None;
            state.browse.prompt = Some(Prompt::Deck {
                ids: ids.clone(),
                choice: None,
                open: false,
            });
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
