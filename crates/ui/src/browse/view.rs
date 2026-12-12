//! Browse layout: the page shell, search header, table, and the menu and
//! prompts that act on the selection.

use std::borrow::Cow;
use std::collections::HashSet;

use crate::theme::Pad;
use crate::theme::Space;
use ranki_model::{Id, NoteModel};
use rune::{
    Cx, El, GrowthSpec, Key, KeyEvent, ScrollSpec, TextStyle, Tx, col, el, row,
    text,
};
use rune_kit::{self as kit, Dialog};

use crate::{
    app::{Confirmation, State as AppState, on_deck_row, on_row},
    components::{self, Tone},
    decks,
    icons::{
        BURY, CALENDAR_DAYS, CARD_BASIC, DECK_BOOK, ERASER, PAUSE, PENCIL,
        PLAY, REFRESH_CW, SAVE, TAG_THIN, TRASH, UNBURY, UNDO,
    },
    menu,
    theme::{self, Style},
};

use super::{
    MIN_WIDE_TABLE_WIDTH, Prompt,
    actions::{
        bury_cards, change_note_types, edit_card, edit_tags, forget_cards,
        move_cards, navigation_keys, open_card_menu, open_deck_menu,
        reschedule_cards, set_due_cards, shortcut_keys, suspend_cards,
    },
    data::{BrowseEntry, load_rows, load_visible_rows},
    metrics::{
        FIELD_PAD_X, GRID_GAP, HEADER_GAP, MOBILE_PREVIEW_MAX_RATIO,
        MOBILE_PREVIEW_MIN_HEIGHT, PAGE_GAP, PAGE_PAD_BOTTOM_DESKTOP,
        PAGE_PAD_BOTTOM_MOBILE, PAGE_PAD_TOP_DESKTOP, PAGE_PAD_TOP_MOBILE,
        PREVIEW_WIDTH, ROW_MIN_HEIGHT, TABLE_MIN_HEIGHT, TITLE_SIZE,
        TITLE_TRACKING, columns, is_wide,
    },
    query::schedule_refresh,
    table::{card_row, empty_state, group_row, header_row, row_offsets},
};

/// How far a control that cannot act right now fades.
const DISABLED_ALPHA: f32 = 0.45;

fn content_width(state: &AppState, pad_x: f32) -> f32 {
    let nav_width = state.nav.width(state);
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
        let style = Style::new(colors, state.theme());
        let kit = state.kit();
        let compact = theme::compact_content(state.width);
        let (pad_x, pt, pb) = theme::page_padding(compact);
        let mobile = theme::is_mobile_width(state.width);
        let content_width = content_width(state, pad_x.px());
        let header_inline = !mobile
            && content_width
                >= components::SEARCH_WIDTH + HEADER_GAP.px() + 100.0;
        let table_width = content_width - PREVIEW_WIDTH - GRID_GAP.px();
        let wide = is_wide(state.width) && table_width >= MIN_WIDE_TABLE_WIDTH;
        let header_height = if header_inline {
            theme::BUTTON_HEIGHT
        } else {
            35.0 + HEADER_GAP.px() + theme::BUTTON_HEIGHT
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
                - PAGE_PAD_TOP_DESKTOP.px()
                - PAGE_PAD_BOTTOM_DESKTOP.px()
                - header_height
                - PAGE_GAP.px()
        } else {
            height
                - PAGE_PAD_TOP_MOBILE.px()
                - PAGE_PAD_BOTTOM_MOBILE.px()
                - nav_height
                - header_height
                - PAGE_GAP.px()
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
        let table_room = body_height - GRID_GAP.px() - preview_max;
        let page_scroll = !wide && table_room < TABLE_MIN_HEIGHT;
        let title = Self::title(colors);
        let search = self.search_field(style, mobile);
        let header = if header_inline {
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap_by(HEADER_GAP)
                .child(title)
                .child(search)
        } else {
            col().w_full().gap_by(HEADER_GAP).child(title).child(search)
        };
        let table = self.table(state, &kit, table_columns, page_scroll);
        let panel_width = if wide { PREVIEW_WIDTH } else { content_width };
        // The field border is painted inside the box, so the last term is a
        // margin rather than layout room.
        let field_width = (panel_width
            - 2.0 * theme::PANEL_PADDING.px()
            - 2.0 * FIELD_PAD_X.px()
            - 2.0 * theme::BORDER_WIDTH)
            .max(0.0);
        let detail = self.detail(state, wide, preview_max, field_width);
        // The stacked body fills the window and scrolls only when it cannot.
        let mut stack = col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .min_w(0.0)
            .gap_by(GRID_GAP);
        if page_scroll {
            stack = stack.scroll(ScrollSpec::default());
        }
        let body = if wide {
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .min_w(0.0)
                .gap_by(GRID_GAP)
                .items_start()
                .child(table.h_full())
                .child(detail)
        } else {
            stack.child(table).child(detail)
        };
        let page = col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .min_w(0.0)
            .gap_by(PAGE_GAP)
            .child(header);
        col()
            .key("browse-page")
            .w_full()
            .h_full()
            .fill(colors.mantle)
            .pad_x(pad_x)
            .pad_t(pt)
            .pad_b(pb)
            .gap_by(PAGE_GAP)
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

    /// The one search bar the app draws, sized to the header.
    fn search_field(&self, style: Style, mobile: bool) -> El {
        components::SearchBar::new(style, "browse-search", &self.search, mobile)
            // The browser reads the whole query language, which nothing else
            // on the screen explains.
            .hint("Search cards, e.g. tag:verbs")
            .on_edit(|state: &mut AppState| &mut state.browse.search)
            .on_change(schedule_refresh)
            .build()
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
        columns: (f32, f32, f32, f32, f32),
        page_scroll: bool,
    ) -> El {
        let style = Style::new(state.colors(), state.theme());
        let colors = style.colors;
        let mut table = col()
            .key("browse-table")
            .w_full()
            .min_h(TABLE_MIN_HEIGHT)
            .min_w(0.0)
            .on_any_press(move |state: &mut AppState, button, press, tx| {
                // At a phone width a secondary press is a touch long-press,
                // which the row itself handles by entering touch selection
                // mode. Routing it here too would open the card menu over
                // that and toggle the card a second time. Wider windows
                // keep this right-click route.
                if !theme::is_mobile_width(state.width) {
                    on_row(tx, "browse-table", button, press, open_card_menu);
                }
                on_deck_row(
                    tx,
                    "browse-table",
                    button,
                    press,
                    |state, id, at| open_deck_menu(state, id, Some(at), false),
                );
            });
        if !page_scroll {
            table = table.grow(1.0).scroll(ScrollSpec::default());
        }
        if !self.hits.is_empty() {
            table = table.child(header_row(
                columns,
                colors,
                !page_scroll,
                self.sort,
                self.sort_descending,
            ));
        }
        let line_columns = columns;
        let fold_offsets = row_offsets(state);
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
                    let fold_offset =
                        fold_offsets.get(index).copied().unwrap_or(0.0);
                    match entry {
                        BrowseEntry::Group(group) => {
                            let deck_id = group.deck_id;
                            let menu_lit = deck_id.is_some_and(|id| {
                                app.decks_ui
                                    .menu
                                    .is_some_and(|menu| menu.lit_for(id))
                            });
                            group_row(
                                group,
                                deck_id,
                                menu_lit,
                                line_columns,
                                colors,
                                fold_offset,
                                app.animations(),
                            )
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
                                app.browse.selection.contains(&id),
                                line_columns,
                                colors,
                                fold_offset,
                                app.animations(),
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
            components::panel_frame(style, table)
        } else {
            components::scrolling_panel(kit, style, table)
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
        // The deck rows open the menu the decks screen draws, and the
        // dialogs its Rename and Export rows open draw with it, so the
        // menu works the same from here.
        decks::menu_overlay(state, kit, layer);
        decks::dialogs_overlay(state, kit, layer);
        match &self.prompt {
            Some(Prompt::Deck { ids, choice, open }) => {
                deck_prompt(state, ids, *choice, *open, layer, kit);
            }
            Some(Prompt::NoteType { ids, choice, open }) => {
                note_type_prompt(state, ids, *choice, *open, layer, kit);
            }
            Some(Prompt::Tags { .. }) => {
                tag_prompt(state, layer, kit);
            }
            Some(Prompt::Reschedule { ids }) => {
                reschedule_prompt(state, ids, layer, kit);
            }
            Some(Prompt::SetDue { ids }) => {
                set_due_prompt(state, ids, layer, kit);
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
            .item(suspend_item(ids.clone(), !menu.unsuspend))
            .item(bury_item(ids.clone(), !menu.unbury))
            .separator()
            .item(tags_item(ids.clone()))
            .item(deck_item(ids.clone()))
            .item(note_type_item(ids.clone()))
            .separator()
            .item(forget_item(ids.clone(), false))
            .item(forget_item(ids.clone(), true))
            .item(reschedule_item(ids.clone()))
            .item(set_due_item(ids.clone()))
            .separator()
            .item(remove_item(ids, menu.front.clone()))
            .on_close(|state: &mut AppState| state.browse.menu = None)
            .build(kit, layer);
    }
}

/// Shuts whichever dropdown is open, after a choice or a press outside it.
const fn close_dropdown(state: &mut AppState) {
    match &mut state.browse.prompt {
        Some(Prompt::Deck { open, .. } | Prompt::NoteType { open, .. }) => {
            *open = false;
        }
        Some(
            Prompt::Tags { .. }
            | Prompt::Reschedule { .. }
            | Prompt::SetDue { .. },
        )
        | None => {}
    }
}

/// Opens or shuts the prompt's dropdown, as its trigger's press does.
const fn toggle_dropdown(state: &mut AppState) {
    match &mut state.browse.prompt {
        Some(Prompt::Deck { open, .. } | Prompt::NoteType { open, .. }) => {
            *open = !*open;
        }
        Some(
            Prompt::Tags { .. }
            | Prompt::Reschedule { .. }
            | Prompt::SetDue { .. },
        )
        | None => {}
    }
}

/// A prompt with one select field and a footer, mounted above the shell.
///
/// The listbox is mounted after the panel: before it, it would take the
/// panel's place in the layer, and Rune would remount the dialog on each open.
#[expect(
    clippy::too_many_arguments,
    reason = "a prompt is its dialog, select, choices, footer, and handler"
)]
fn select_prompt(
    state: &AppState,
    layer: &mut Vec<El>,
    kit: &kit::Kit,
    dialog_key: &'static str,
    title: &'static str,
    description: &'static str,
    select_key: &'static str,
    label: &'static str,
    names: &[String],
    current: Option<&str>,
    placeholder: &'static str,
    open: bool,
    footer: El,
    on_choose: impl Fn(&mut AppState, &str, &mut Tx) + Clone + 'static,
) {
    let width = prompt_width(state);
    let mut popups = Vec::new();
    // The listbox opens as wide as the field it hangs under.
    let select = kit::Select::new(select_key, names)
        .label(label)
        .appearance(kit::SelectAppearance::Field)
        .fill()
        .current(current)
        .placeholder(placeholder)
        .open(open)
        .menu_width(width - 2.0 * Space::SECTION.px())
        .on_toggle(toggle_dropdown)
        .on_close(close_dropdown)
        .on_choose(on_choose);
    let field = kit::Field::new()
        .label(label)
        .control(select.build(kit, &mut popups))
        .build(kit);
    let body = col()
        .w_full()
        .pad_x(Space::SECTION)
        .pad_b(Space::SECTION)
        .gap_by(Space::BLOCK)
        .child(field)
        .child(footer);
    Dialog::new(dialog_key, title)
        .preserve_focus_on_body_press(false)
        .description(description)
        .width(width)
        .fit()
        .open(true)
        .on_close(|app: &mut AppState| app.browse.prompt = None)
        .child(body)
        .build(kit, layer);
    layer.append(&mut popups);
}

/// A prompt's footer: its confirm button, dimmed until the choice enables it.
#[expect(
    clippy::too_many_arguments,
    reason = "a footer action is its style, glyph, key, label, and handler"
)]
fn prompt_actions(
    style: Style,
    glyph: &'static rune::Icon,
    key: &'static str,
    label: &'static str,
    enabled: bool,
    on_confirm: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let button = components::dialog_button(
        style,
        Tone::Primary,
        glyph,
        key,
        label,
        None,
    );
    let confirm = if enabled {
        button.on_press_tx(on_confirm)
    } else {
        button.disabled(true).dim(DISABLED_ALPHA)
    };
    row()
        .w_full()
        .gap_by(Space::GROUP)
        .justify_end()
        .child(confirm)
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
    let names = state
        .decks
        .iter()
        .map(|deck| components::deck_label(&deck.name))
        .collect::<Vec<_>>();
    let current = choice
        .and_then(|id| state.decks.iter().find(|deck| deck.id == id))
        .map(|deck| components::deck_label(&deck.name));
    select_prompt(
        state,
        layer,
        kit,
        "browse-deck-prompt",
        "Move to deck",
        "Choose the deck the selected cards move to.",
        "browse-deck-select",
        "Deck",
        &names,
        current.as_deref(),
        "Choose a deck",
        open,
        deck_actions(state, ids.to_vec(), choice),
        |s: &mut AppState, name: &str, _tx: &mut Tx| {
            let chosen = s
                .decks
                .iter()
                .find(|deck| components::deck_label(&deck.name) == name)
                .map(|deck| deck.id);
            if let Some(Prompt::Deck { choice, .. }) = &mut s.browse.prompt {
                *choice = chosen;
            }
            close_dropdown(s);
        },
    );
}

/// The prompt's footer: Move, once a deck is chosen.
fn deck_actions(state: &AppState, ids: Vec<Id>, choice: Option<Id>) -> El {
    let style = Style::new(state.colors(), state.theme());
    prompt_actions(
        style,
        &DECK_BOOK,
        "browse-deck-move",
        "Move",
        choice.is_some(),
        move |state: &mut AppState, _tx: &mut Tx| {
            state.browse.prompt = None;
            if let Some(deck_id) = choice {
                move_cards(state, &ids, deck_id);
            }
        },
    )
}

/// The installed note types a selection can turn into, leaving out the image
/// occlusion type, whose masks a plain field change cannot build. The add form
/// lists uninstalled stock types with id 0 in the same cache, and those have no
/// model to write.
fn note_type_choices(state: &AppState) -> Vec<&NoteModel> {
    state
        .models
        .iter()
        .filter(|model| model.id != 0 && !model.is_image_occlusion())
        .collect()
}

/// The note-type picker the change action opens.
#[expect(
    clippy::too_many_arguments,
    reason = "an overlay needs its state, cards, choice, open state, layer,
              and kit"
)]
fn note_type_prompt(
    state: &AppState,
    ids: &[Id],
    choice: Option<Id>,
    open: bool,
    layer: &mut Vec<El>,
    kit: &kit::Kit,
) {
    let models = note_type_choices(state);
    let names = models
        .iter()
        .map(|model| model.name.clone())
        .collect::<Vec<_>>();
    let current = choice
        .and_then(|id| models.iter().find(|model| model.id == id))
        .map(|model| model.name.clone());
    select_prompt(
        state,
        layer,
        kit,
        "browse-note-type-prompt",
        "Change note type",
        "The selected notes become this type. Fields carry over by \
         position, and a note that would make no cards is skipped.",
        "browse-note-type-select",
        "Note type",
        &names,
        current.as_deref(),
        "Choose a type",
        open,
        note_type_actions(state, ids.to_vec(), choice),
        |s: &mut AppState, name: &str, _tx: &mut Tx| {
            let chosen = note_type_choices(s)
                .iter()
                .find(|model| model.name == name)
                .map(|model| model.id);
            if let Some(Prompt::NoteType { choice, .. }) = &mut s.browse.prompt
            {
                *choice = chosen;
            }
            close_dropdown(s);
        },
    );
}

/// The note-type prompt's footer: Change, once a type is chosen.
fn note_type_actions(state: &AppState, ids: Vec<Id>, choice: Option<Id>) -> El {
    let style = Style::new(state.colors(), state.theme());
    prompt_actions(
        style,
        &CARD_BASIC,
        "browse-note-type-change",
        "Change",
        choice.is_some(),
        move |state: &mut AppState, _tx: &mut Tx| {
            state.browse.prompt = None;
            if let Some(model_id) = choice {
                change_note_types(state, &ids, model_id);
            }
        },
    )
}

/// The tag prompt the Edit tags action opens, with the selection's tags
/// already entered as chips.
fn tag_prompt(state: &AppState, layer: &mut Vec<El>, kit: &kit::Kit) {
    let colors = state.colors();
    let style = Style::new(colors, state.theme());
    let title = "Edit tags";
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
                    save_tags(s);
                })
                .build(kit),
        );
    let save = components::dialog_button(
        style,
        Tone::Primary,
        &SAVE,
        "browse-tags-save",
        "Save",
        (!theme::is_mobile_width(state.width)).then_some("Enter"),
    )
    .on_press_tx(move |s: &mut AppState, _tx: &mut Tx| {
        save_tags(s);
    });
    let body = col()
        .w_full()
        .pad(Space::SECTION)
        .pad_t(Space::NONE)
        .gap_by(Space::SECTION)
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
                .gap_by(Space::GROUP)
                .justify_end()
                .child(save),
        );
    Dialog::new("browse-tag-prompt", title)
        .preserve_focus_on_body_press(false)
        .description(
            "Remove a chip or type a new tag. Tags belong to the note, so \
             every card it makes gets them.",
        )
        .width(prompt_width(state))
        .fit()
        .open(true)
        .on_close(|app: &mut AppState| close_tags(app))
        .child(components::dialog_body(body))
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

/// Writes the tags in the prompt onto the selected cards' notes: the ones
/// the user added go on, and the ones they removed come off.
fn save_tags(state: &mut AppState) {
    let Some(Prompt::Tags { ids, original }) = state.browse.prompt.clone()
    else {
        return;
    };
    let tags = components::tags::collected(
        &state.browse.tag_chips,
        &state.browse.tag_input,
    );
    state.browse.prompt = None;
    state.browse.tag_input.clear();
    state.browse.tag_chips.clear();
    let has = |list: &[String], tag: &str| {
        list.iter().any(|known| known.eq_ignore_ascii_case(tag))
    };
    let add = tags
        .iter()
        .filter(|tag| !has(&original, tag))
        .cloned()
        .collect::<Vec<_>>();
    let remove = original
        .iter()
        .filter(|tag| !has(&tags, tag))
        .cloned()
        .collect::<Vec<_>>();
    if add.is_empty() && remove.is_empty() {
        return;
    }
    edit_tags(state, &ids, &add, &remove);
}

fn edit_item(id: Id, note_id: Id) -> kit::MenuItem {
    menu::item("Edit", &PENCIL).key("browse-edit").on_select_tx(
        move |state: &mut AppState, tx: &mut Tx| {
            edit_card(state, id, note_id, tx);
        },
    )
}

fn suspend_item(ids: Vec<Id>, suspend: bool) -> kit::MenuItem {
    let (label, key, icon) = if suspend {
        ("Suspend", "browse-suspend", &PAUSE)
    } else {
        ("Unsuspend", "browse-unsuspend", &PLAY)
    };
    menu::toggle_item(
        label,
        key,
        icon,
        move |state: &mut AppState, _tx: &mut Tx| {
            suspend_cards(state, &ids, suspend);
        },
    )
    .help(if suspend {
        "Stop them appearing in study until unsuspended."
    } else {
        "Let them appear in study again."
    })
}

fn bury_item(ids: Vec<Id>, bury: bool) -> kit::MenuItem {
    let (label, key, icon) = if bury {
        ("Bury", "browse-bury", &BURY)
    } else {
        ("Unbury", "browse-unbury", &UNBURY)
    };
    menu::toggle_item(
        label,
        key,
        icon,
        move |state: &mut AppState, _tx: &mut Tx| {
            bury_cards(state, &ids, bury);
        },
    )
    .help(if bury {
        "Hide them until tomorrow."
    } else {
        "Let them appear in study again."
    })
}

fn tags_item(ids: Vec<Id>) -> kit::MenuItem {
    menu::toggle_item(
        "Edit tags",
        "browse-edit-tags",
        &TAG_THIN,
        move |state: &mut AppState, tx: &mut Tx| {
            let original = selection_tags(state, &ids);
            state.browse.tag_input.clear();
            state.browse.tag_chips.clone_from(&original);
            state.browse.prompt = Some(Prompt::Tags {
                ids: ids.clone(),
                original,
            });
            tx.focus("browse-tags-input", true);
        },
    )
}

/// Every tag any note behind `ids` carries, in first-seen order. Saving
/// the prompt then removes a dropped chip only where a note carries it
/// and adds a typed tag everywhere, leaving other tags untouched.
fn selection_tags(state: &mut AppState, ids: &[Id]) -> Vec<String> {
    let missing = ids
        .iter()
        .copied()
        .filter(|id| !state.browse.rows.contains_key(id))
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        let _ = load_rows(state, &missing);
    }
    let mut seen_notes = HashSet::new();
    let mut tags: Vec<String> = Vec::new();
    for id in ids {
        let Some(row) = state.browse.rows.get(id) else {
            continue;
        };
        if !seen_notes.insert(row.note.id) {
            continue;
        }
        let fresh = row
            .tags
            .iter()
            .filter(|tag| {
                !tags.iter().any(|known| known.eq_ignore_ascii_case(tag))
            })
            .cloned()
            .collect::<Vec<_>>();
        tags.extend(fresh);
    }
    tags
}

fn deck_item(ids: Vec<Id>) -> kit::MenuItem {
    menu::toggle_item(
        "Move to deck",
        "browse-move",
        &DECK_BOOK,
        move |state: &mut AppState, _tx: &mut Tx| {
            state.browse.prompt = Some(Prompt::Deck {
                ids: ids.clone(),
                choice: None,
                open: false,
            });
        },
    )
}

fn note_type_item(ids: Vec<Id>) -> kit::MenuItem {
    menu::toggle_item(
        "Change note type",
        "browse-note-type",
        &CARD_BASIC,
        move |state: &mut AppState, _tx: &mut Tx| {
            state.browse.prompt = Some(Prompt::NoteType {
                ids: ids.clone(),
                choice: None,
                open: false,
            });
        },
    )
}

fn remove_item(ids: Vec<Id>, front: String) -> kit::MenuItem {
    let label = if ids.len() > 1 {
        format!("Remove {} cards", ids.len())
    } else {
        String::from("Remove")
    };
    menu::item(label, &TRASH)
        .key("browse-remove")
        .danger(true)
        .on_select_tx(move |state: &mut AppState, _tx: &mut Tx| {
            state.browse.menu = None;
            state.confirmation = Some(Confirmation::RemoveCards {
                ids: ids.clone(),
                front: front.clone(),
            });
        })
}

fn forget_item(ids: Vec<Id>, reset_counts: bool) -> kit::MenuItem {
    let (label, key, icon) = if reset_counts {
        ("Reset progress", "browse-reset-progress", &UNDO)
    } else {
        ("Forget", "browse-forget", &ERASER)
    };
    let help = if reset_counts {
        if ids.len() == 1 {
            "Return this card to new and clear its repetition and lapse counts."
        } else {
            "Return these cards to new and clear their repetition and lapse counts."
        }
    } else if ids.len() == 1 {
        "Return this card to new. Its repetition and lapse counts stay."
    } else {
        "Return these cards to new. Their repetition and lapse counts stay."
    };
    menu::item(label, icon).key(key).help(help).on_select_tx(
        move |state: &mut AppState, _tx: &mut Tx| {
            state.browse.menu = None;
            forget_cards(state, &ids, reset_counts);
        },
    )
}

fn reschedule_item(ids: Vec<Id>) -> kit::MenuItem {
    menu::item("Reschedule", &REFRESH_CW)
        .key("browse-reschedule")
        .on_select_tx(move |state: &mut AppState, tx: &mut Tx| {
            state.browse.menu = None;
            state.browse.schedule_input.clear();
            state.browse.prompt = Some(Prompt::Reschedule { ids: ids.clone() });
            tx.focus("browse-reschedule-input", true);
        })
}

fn set_due_item(ids: Vec<Id>) -> kit::MenuItem {
    menu::item("Set due date", &CALENDAR_DAYS)
        .key("browse-set-due-date")
        .on_select_tx(move |state: &mut AppState, tx: &mut Tx| {
            state.browse.menu = None;
            state.browse.due_input.clear();
            state.browse.prompt = Some(Prompt::SetDue { ids: ids.clone() });
            tx.focus("browse-set-due-input", true);
        })
}

/// The interval the reschedule prompt holds, in days.
fn schedule_days(state: &AppState) -> Option<i32> {
    let days = state
        .browse
        .schedule_input
        .text
        .trim()
        .parse::<i32>()
        .ok()?;
    (days >= 1).then_some(days)
}

/// The date the set due date prompt names.
fn due_date(state: &AppState) -> Option<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(
        state.browse.due_input.text.trim(),
        "%Y-%m-%d",
    )
    .ok()
}

fn save_reschedule(state: &mut AppState) {
    let Some(Prompt::Reschedule { ids }) = state.browse.prompt.clone() else {
        return;
    };
    let Some(days) = schedule_days(state) else {
        return;
    };
    state.browse.prompt = None;
    state.browse.schedule_input.clear();
    reschedule_cards(state, &ids, days);
}

fn save_set_due(state: &mut AppState) {
    let Some(Prompt::SetDue { ids }) = state.browse.prompt.clone() else {
        return;
    };
    let Some(target) = due_date(state) else {
        return;
    };
    state.browse.prompt = None;
    state.browse.due_input.clear();
    set_due_cards(state, &ids, target);
}

/// The reschedule prompt: one interval in days for the whole selection.
#[expect(
    clippy::too_many_arguments,
    reason = "a prompt needs state, cards, layer, and kit"
)]
fn reschedule_prompt(
    state: &AppState,
    ids: &[Id],
    layer: &mut Vec<El>,
    kit: &kit::Kit,
) {
    let style = Style::new(state.colors(), state.theme());
    let entry = col().key("browse-reschedule-input").child(
        kit::TextInput::new(&state.browse.schedule_input)
            .width(None)
            .label("Interval in days")
            .placeholder("30")
            .on_edit(|s: &mut AppState| &mut s.browse.schedule_input)
            .on_submit(|s: &mut AppState, _tx: &mut Tx| save_reschedule(s))
            .build(kit),
    );
    let field = col()
        .key("browse-reschedule-field")
        .w_full()
        .min_w(0.0)
        .gap_by(Space::GROUP)
        .child(
            text("Interval in days")
                .font(TextStyle::new(13.0, 600.0))
                .color(state.colors().text),
        )
        .child(entry);
    let button = components::dialog_button(
        style,
        Tone::Primary,
        &REFRESH_CW,
        "browse-reschedule-save",
        "Reschedule",
        None,
    );
    let confirm = if schedule_days(state).is_some() {
        button.on_press_tx(|s: &mut AppState, _tx: &mut Tx| save_reschedule(s))
    } else {
        button.disabled(true).dim(DISABLED_ALPHA)
    };
    let _ = ids;
    let body = col()
        .w_full()
        .pad_x(Space::SECTION)
        .pad_b(Space::SECTION)
        .gap_by(Space::BLOCK)
        .child(field)
        .child(
            row()
                .w_full()
                .gap_by(Space::GROUP)
                .justify_end()
                .child(confirm),
        );
    Dialog::new("browse-reschedule-prompt", "Reschedule cards")
        .preserve_focus_on_body_press(false)
        .description("The selected cards come due this many days from today.")
        .width(prompt_width(state))
        .fit()
        .open(true)
        .on_close(|app: &mut AppState| {
            app.browse.prompt = None;
            app.browse.schedule_input.clear();
        })
        .child(components::dialog_body(body))
        .build(kit, layer);
}

/// The set due date prompt: one date for the whole selection.
#[expect(
    clippy::too_many_arguments,
    reason = "a prompt needs state, cards, layer, and kit"
)]
fn set_due_prompt(
    state: &AppState,
    ids: &[Id],
    layer: &mut Vec<El>,
    kit: &kit::Kit,
) {
    let style = Style::new(state.colors(), state.theme());
    let entry = col().key("browse-set-due-input").child(
        kit::TextInput::new(&state.browse.due_input)
            .width(None)
            .label("Due date")
            .placeholder("2026-12-25")
            .on_edit(|s: &mut AppState| &mut s.browse.due_input)
            .on_submit(|s: &mut AppState, _tx: &mut Tx| save_set_due(s))
            .build(kit),
    );
    let field = col()
        .key("browse-set-due-field")
        .w_full()
        .min_w(0.0)
        .gap_by(Space::GROUP)
        .child(
            text("Due date")
                .font(TextStyle::new(13.0, 600.0))
                .color(state.colors().text),
        )
        .child(entry);
    let button = components::dialog_button(
        style,
        Tone::Primary,
        &CALENDAR_DAYS,
        "browse-set-due-save",
        "Set due date",
        None,
    );
    let confirm = if due_date(state).is_some() {
        button.on_press_tx(|s: &mut AppState, _tx: &mut Tx| save_set_due(s))
    } else {
        button.disabled(true).dim(DISABLED_ALPHA)
    };
    let _ = ids;
    let body = col()
        .w_full()
        .pad_x(Space::SECTION)
        .pad_b(Space::SECTION)
        .gap_by(Space::BLOCK)
        .child(field)
        .child(
            row()
                .w_full()
                .gap_by(Space::GROUP)
                .justify_end()
                .child(confirm),
        );
    Dialog::new("browse-set-due-prompt", "Set due date")
        .preserve_focus_on_body_press(false)
        .description(
            "The selected cards become review cards due on this date, as YYYY-MM-DD.",
        )
        .width(prompt_width(state))
        .fit()
        .open(true)
        .on_close(|app: &mut AppState| {
            app.browse.prompt = None;
            app.browse.due_input.clear();
        })
        .child(components::dialog_body(body))
        .build(kit, layer);
}
