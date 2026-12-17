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
    app::{Confirmation, State as AppState, TablePress, on_deck_row, on_row},
    components::{self, BuildButton as _, Tone},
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
        bury_cards, change_note_types, forget_cards, move_cards,
        navigation_keys, open_card_menu, reschedule_cards, set_due_cards,
        shortcut_keys, suspend_cards,
    },
    data::{BrowseEntry, load_rows, load_visible_rows},
    detail::DetailLayout,
    metrics::{
        Columns, FIELD_PAD_X, GRID_GAP, HEADER_GAP, MOBILE_PREVIEW_MAX_RATIO,
        MOBILE_PREVIEW_MIN_HEIGHT, PAGE_GAP, PAGE_PAD_BOTTOM_DESKTOP,
        PAGE_PAD_BOTTOM_MOBILE, PAGE_PAD_TOP_DESKTOP, PAGE_PAD_TOP_MOBILE,
        PREVIEW_WIDTH, ROW_MIN_HEIGHT, TABLE_MIN_HEIGHT, TITLE_SIZE,
        TITLE_TRACKING, is_wide,
    },
    query::schedule_refresh,
    table::{HeaderStyle, RowView, empty_state, header_row, row_offsets},
};

const DISABLED_ALPHA: f32 = 0.45;

fn content_width(state: &AppState, pad_x: f32) -> f32 {
    let nav_width = state.nav.width(state);
    (state.width
        - theme::visible_nav_width(state.width, nav_width)
        - 2.0 * pad_x)
        .max(0.0)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HeaderLayout {
    Stacked,
    Inline,
}

fn open_deck_row(state: &mut AppState, id: Id, at: rune::PointerPress) {
    state.open_deck_menu(id, Some(at));
}

struct BrowseRows {
    columns: Columns,
    colors: theme::Palette,
    fold_offsets: Vec<f32>,
}

impl BrowseRows {
    fn row(&self, app: &AppState, index: usize) -> El {
        let Some(entry) = app.browse.entries.get(index) else {
            return el();
        };
        let fold_offset = self.fold_offsets.get(index).copied().unwrap_or(0.0);
        RowView {
            state: app,
            columns: self.columns,
            colors: self.colors,
            fold_offset,
            animations: app.animations(),
        }
        .entry(entry)
    }
}

fn entry_key(app: &AppState, index: usize) -> Cow<'_, str> {
    let Some(entry) = app.browse.entries.get(index) else {
        return Cow::Borrowed("browse-row-missing");
    };
    match entry {
        BrowseEntry::Group(group) => {
            Cow::Owned(format!("browse-group-{}", group.path))
        }
        BrowseEntry::Card { row } => Cow::Owned(format!(
            "browse-row-{}",
            app.browse.hits.get(*row).map_or(0, |hit| hit.card_id)
        )),
    }
}

use std::ops::Range;
fn visible_rows(app: &mut AppState, range: Range<usize>) -> bool {
    load_visible_rows(app, range)
}

fn reschedule_click(state: &mut AppState, _tx: &mut Tx) {
    save_reschedule(state);
}
fn table_press(state: &AppState, press: TablePress<'_>, tx: &mut Tx) {
    if !theme::is_mobile_width(state.width) {
        on_row(tx, press, open_card_menu);
    }
    on_deck_row(tx, press, open_deck_row);
}

fn choose_deck_prompt(s: &mut AppState, name: &str) {
    let chosen = s
        .decks
        .iter()
        .find(|deck| components::deck_label(&deck.name) == name)
        .map(|deck| deck.id);
    if let Some(Prompt::Deck { choice, .. }) = &mut s.browse.prompt {
        *choice = chosen;
    }
    close_dropdown(s);
}

fn choose_note_type_prompt(s: &mut AppState, name: &str) {
    let chosen = note_type_choices(s)
        .iter()
        .find(|model| model.name == name)
        .map(|model| model.id);
    if let Some(Prompt::NoteType { choice, .. }) = &mut s.browse.prompt {
        *choice = chosen;
    }
    close_dropdown(s);
}

struct PageLayout<'a> {
    state: &'a AppState,
    kit: kit::Kit,
    style: Style,
    header: HeaderLayout,
    page_scroll: bool,
    columns: Columns,
    preview_max: f32,
    field_width: f32,
    pad_x: Space,
    pad_top: Space,
    pad_bottom: Space,
}

impl<'a> PageLayout<'a> {
    fn new(state: &'a AppState, cx: &Cx<AppState>) -> Self {
        let style = Style::new(state.colors(), state.theme());
        let compact = theme::compact_content(state.width);
        let mobile = theme::is_mobile_width(state.width);
        let (pad_x, pad_top, pad_bottom) = theme::page_padding(compact);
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
        let height =
            (state.height - cx.keyboard_inset() - cx.safe_area()[0]).max(0.0);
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
        let preview_max = if wide {
            body_height
        } else {
            (height * MOBILE_PREVIEW_MAX_RATIO).max(MOBILE_PREVIEW_MIN_HEIGHT)
        };
        let table_room = body_height - GRID_GAP.px() - preview_max;
        let page_scroll = !wide && table_room < TABLE_MIN_HEIGHT;
        let panel_width = if wide { PREVIEW_WIDTH } else { content_width };
        let field_width = (panel_width
            - 2.0 * theme::PANEL_PADDING.px()
            - 2.0 * FIELD_PAD_X.px()
            - 2.0 * theme::BORDER_WIDTH)
            .max(0.0);
        Self {
            state,
            kit: state.kit(),
            style,
            header: if header_inline {
                HeaderLayout::Inline
            } else {
                HeaderLayout::Stacked
            },
            page_scroll,
            columns: Columns::for_width(wide),
            preview_max,
            field_width,
            pad_x,
            pad_top,
            pad_bottom,
        }
    }

    fn header(&self, browse: &super::State) -> El {
        let colors = self.style.colors;
        let title = components::page_title("Browse", colors.text)
            .key("browse-title")
            .font(TextStyle::new(TITLE_SIZE, 700.0).tracking(TITLE_TRACKING))
            .color(colors.text);
        let search = self.search_field(browse);
        if self.header == HeaderLayout::Inline {
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap_by(HEADER_GAP)
                .child(title)
                .child(search)
        } else {
            col().w_full().gap_by(HEADER_GAP).child(title).child(search)
        }
    }

    fn search_field(&self, browse: &super::State) -> El {
        components::SearchBar::new(&self.kit, self.style, &browse.search)
            .key("browse-search")
            .layout(if theme::is_mobile_width(self.state.width) {
                components::SearchLayout::Mobile
            } else {
                components::SearchLayout::Desktop
            })
            .hint("Search cards, e.g. tag:verbs")
            .on_edit(|state: &mut AppState| &mut state.browse.search)
            .on_change(schedule_refresh)
            .build()
    }

    fn render(&self, browse: &super::State) -> El {
        let colors = self.style.colors;
        let header = self.header(browse);
        let table = self.table(browse);
        let detail = browse.detail(
            self.state,
            &DetailLayout {
                wide: self.columns.is_wide(),
                max_height: self.preview_max,
                field_width: self.field_width,
            },
        );
        let mut stack = col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .min_w(0.0)
            .gap_by(GRID_GAP);
        if self.page_scroll {
            stack = stack.scroll(ScrollSpec::default());
        }
        let body = if self.columns.is_wide() {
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
            .pad_x(self.pad_x)
            .pad_t(self.pad_top)
            .pad_b(self.pad_bottom)
            .gap_by(PAGE_GAP)
            .focusable(true)
            .on_key(shortcut_keys)
            .on_key_preview(navigation_keys)
            .child(page.child(body))
    }

    fn table(&self, browse: &super::State) -> El {
        let table = col()
            .key("browse-table")
            .w_full()
            .min_h(TABLE_MIN_HEIGHT)
            .min_w(0.0)
            .on_any_press(|state: &mut AppState, button, press, tx| {
                table_press(
                    state,
                    TablePress {
                        table: "browse-table",
                        button,
                        press,
                    },
                    tx,
                );
            });
        self.with_rows(table, browse)
    }

    fn with_rows(&self, mut table: El, browse: &super::State) -> El {
        let colors = self.style.colors;
        let style = self.style;
        let state = self.state;
        let columns = self.columns;
        let page_scroll = self.page_scroll;
        if !page_scroll {
            table = table.grow(1.0).scroll(ScrollSpec::default());
        }
        if !browse.hits.is_empty() {
            table = table.child(header_row(
                columns,
                HeaderStyle {
                    colors,
                    active: browse.sort,
                    descending: browse.sort_descending,
                },
                !page_scroll,
            ));
        }
        let rows = BrowseRows {
            columns,
            colors,
            fold_offsets: row_offsets(state),
        };
        let list = col()
            .key("browse-rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                browse.entries.len(),
                ROW_MIN_HEIGHT,
                entry_key,
                move |app: &AppState, index| rows.row(app, index),
            )
            .virtual_rows_version(browse.revision)
            .on_visible_rows(visible_rows);
        table.push_child(list);
        if browse.hits.is_empty() {
            table.push_child(empty_state(
                state,
                style,
                browse.error.as_deref(),
            ));
        }
        table
    }
}

impl super::State {
    pub fn view(&self, state: &AppState, cx: &Cx<AppState>) -> El {
        PageLayout::new(state, cx).render(self)
    }

    pub fn overlays(&self, state: &AppState, layer: &mut Vec<El>) {
        let kit = state.kit();
        self.card_menu(layer, &kit);
        decks::menu_overlay(state, &kit, layer);
        decks::dialogs_overlay(state, &kit, layer);
        if let Some(prompt) = &self.prompt {
            let mut host = PromptHost {
                state,
                layer,
                kit: &kit,
            };
            host.show(prompt);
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
            .item(suspend_item(
                ids.clone(),
                menu.suspend == super::SuspendChoice::Suspend,
            ))
            .item(bury_item(ids.clone(), menu.bury == super::BuryChoice::Bury))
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

#[derive(Clone, Copy)]
enum SelectKind {
    Deck,
    NoteType,
}

impl SelectKind {
    const fn dialog_key(self) -> &'static str {
        match self {
            Self::Deck => "browse-deck-prompt",
            Self::NoteType => "browse-note-type-prompt",
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Deck => "Move to deck",
            Self::NoteType => "Change note type",
        }
    }

    const fn description(self) -> &'static str {
        match self {
            Self::Deck => "Choose the deck the selected cards move to.",
            Self::NoteType => {
                "The selected notes become this type. Fields carry over by \
                 position, and a note that would make no cards is skipped."
            }
        }
    }

    const fn select_key(self) -> &'static str {
        match self {
            Self::Deck => "browse-deck-select",
            Self::NoteType => "browse-note-type-select",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Deck => "Deck",
            Self::NoteType => "Note type",
        }
    }

    const fn placeholder(self) -> &'static str {
        match self {
            Self::Deck => "Choose a deck",
            Self::NoteType => "Choose a type",
        }
    }

    fn choose(self, state: &mut AppState, name: &str) {
        match self {
            Self::Deck => choose_deck_prompt(state, name),
            Self::NoteType => choose_note_type_prompt(state, name),
        }
    }
}

struct SelectPrompt<'a> {
    state: &'a AppState,
    layer: &'a mut Vec<El>,
    kit: &'a kit::Kit,
    kind: SelectKind,
    names: &'a [String],
    current: Option<&'a str>,
    open: bool,
    footer: El,
}

impl SelectPrompt<'_> {
    fn show(self) {
        let kind = self.kind;
        let width = prompt_width(self.state);
        let mut popups = Vec::new();
        let select = kit::Select::new(kind.select_key(), self.names)
            .label(kind.label())
            .appearance(kit::SelectAppearance::Field)
            .fill()
            .current(self.current)
            .placeholder(kind.placeholder())
            .open(self.open)
            .menu_width(width - 2.0 * Space::SECTION.px())
            .on_toggle(toggle_dropdown)
            .on_close(close_dropdown)
            .on_choose(move |app: &mut AppState, name: &str, _tx: &mut Tx| {
                kind.choose(app, name);
            });
        let field = kit::Field::new()
            .label(kind.label())
            .control(select.build(self.kit, &mut popups))
            .build(self.kit);
        let body = col()
            .w_full()
            .pad_x(Space::SECTION)
            .pad_b(Space::SECTION)
            .gap_by(Space::BLOCK)
            .child(field)
            .child(self.footer);
        Dialog::new(kind.dialog_key(), kind.title())
            .preserve_focus_on_body_press(false)
            .description(kind.description())
            .width(width)
            .fit()
            .open(true)
            .on_close(|app: &mut AppState| app.browse.prompt = None)
            .child(body)
            .build(self.kit, self.layer);
        self.layer.append(&mut popups);
    }
}

struct PromptAction<F> {
    style: Style,
    glyph: &'static rune::Icon,
    key: &'static str,
    label: &'static str,
    enabled: bool,
    on_confirm: F,
}

impl<F> PromptAction<F>
where
    F: Fn(&mut AppState, &mut Tx) + 'static,
{
    fn build(self) -> El {
        let button =
            components::Button::new(self.style, Tone::Primary, self.glyph)
                .key(self.key)
                .app(self.label);
        let confirm = if self.enabled {
            button.on_press_tx(self.on_confirm)
        } else {
            button.disabled(true).dim(DISABLED_ALPHA)
        };
        row()
            .w_full()
            .gap_by(Space::GROUP)
            .justify_end()
            .child(confirm)
    }
}

struct PromptHost<'a> {
    state: &'a AppState,
    layer: &'a mut Vec<El>,
    kit: &'a kit::Kit,
}

impl PromptHost<'_> {
    fn show(&mut self, prompt: &Prompt) {
        match prompt {
            Prompt::Deck { .. } => self.deck_prompt(prompt),
            Prompt::NoteType { .. } => self.note_type_prompt(prompt),
            Prompt::Tags { .. } => self.tags_prompt(),
            Prompt::Reschedule { .. } => self.reschedule_prompt(),
            Prompt::SetDue { .. } => self.set_due_prompt(),
        }
    }

    fn deck_prompt(&mut self, prompt: &Prompt) {
        let Prompt::Deck { ids, choice, open } = prompt else {
            return;
        };
        let state = self.state;
        let kit = self.kit;
        let names = state
            .decks
            .iter()
            .map(|deck| components::deck_label(&deck.name))
            .collect::<Vec<_>>();
        let current = choice
            .and_then(|id| state.decks.iter().find(|deck| deck.id == id))
            .map(|deck| components::deck_label(&deck.name));
        let footer = deck_actions(state, ids.clone(), *choice);
        SelectPrompt {
            state,
            layer: self.layer,
            kit,
            kind: SelectKind::Deck,
            names: &names,
            current: current.as_deref(),
            open: *open,
            footer,
        }
        .show();
    }

    fn note_type_prompt(&mut self, prompt: &Prompt) {
        let Prompt::NoteType { ids, choice, open } = prompt else {
            return;
        };
        let state = self.state;
        let kit = self.kit;
        let models = note_type_choices(state);
        let names = models
            .iter()
            .map(|model| model.name.clone())
            .collect::<Vec<_>>();
        let current = choice
            .and_then(|id| models.iter().find(|model| model.id == id))
            .map(|model| model.name.clone());
        let footer = note_type_actions(state, ids.clone(), *choice);
        SelectPrompt {
            state,
            layer: self.layer,
            kit,
            kind: SelectKind::NoteType,
            names: &names,
            current: current.as_deref(),
            open: *open,
            footer,
        }
        .show();
    }

    fn tags_prompt(&mut self) {
        let state = self.state;
        let kit = self.kit;
        let layer = &mut *self.layer;
        let colors = state.colors();
        let style = Style::new(colors, state.theme());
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
                    .on_key(
                        |s: &mut AppState, event: &KeyEvent, _tx: &mut Tx| {
                            tag_key(s, event)
                        },
                    )
                    .on_submit(move |s: &mut AppState, _tx: &mut Tx| {
                        save_tags(s);
                    })
                    .build(kit),
            );
        let save = components::Button::new(style, Tone::Primary, &SAVE)
            .key("browse-tags-save")
            .keycap((!theme::is_mobile_width(state.width)).then_some("Enter"))
            .app("Save")
            .on_press_tx(move |s: &mut AppState, _tx: &mut Tx| save_tags(s));
        let body = col()
            .w_full()
            .pad(Space::SECTION)
            .pad_t(Space::NONE)
            .gap_by(Space::SECTION)
            .child(
                components::tags::TagField::new(
                    colors,
                    &state.browse.tag_chips,
                    entry,
                )
                .focus(state.browse.tag_input.focused)
                .build::<AppState>(
                    |s: &mut AppState, index| {
                        let _ = s.browse.tag_chips.remove(index);
                    },
                ),
            )
            .child(
                row()
                    .w_full()
                    .gap_by(Space::GROUP)
                    .justify_end()
                    .child(save),
            );
        Dialog::new("browse-tag-prompt", "Edit tags")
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

    fn reschedule_prompt(&mut self) {
        let state = self.state;
        let kit = self.kit;
        let layer = &mut *self.layer;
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
        let button = components::Button::new(style, Tone::Primary, &REFRESH_CW)
            .key("browse-reschedule-save")
            .app("Reschedule");
        let confirm = if schedule_days(state).is_some() {
            button.on_press_tx(reschedule_click)
        } else {
            button.disabled(true).dim(DISABLED_ALPHA)
        };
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
            .description(
                "The selected cards come due this many days from today.",
            )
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

    fn set_due_prompt(&mut self) {
        let state = self.state;
        let kit = self.kit;
        let layer = &mut *self.layer;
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
        let button =
            components::Button::new(style, Tone::Primary, &CALENDAR_DAYS)
                .key("browse-set-due-save")
                .app("Set due date");
        let confirm = if due_date(state).is_some() {
            button.on_press_tx(|s: &mut AppState, _tx: &mut Tx| save_set_due(s))
        } else {
            button.disabled(true).dim(DISABLED_ALPHA)
        };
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
            .description("The selected cards become review cards due on this date, as YYYY-MM-DD.")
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
}

fn prompt_actions_style(state: &AppState) -> Style {
    Style::new(state.colors(), state.theme())
}

fn deck_actions(state: &AppState, ids: Vec<Id>, choice: Option<Id>) -> El {
    PromptAction {
        style: prompt_actions_style(state),
        glyph: &DECK_BOOK,
        key: "browse-deck-move",
        label: "Move",
        enabled: choice.is_some(),
        on_confirm: move |state: &mut AppState, _tx: &mut Tx| {
            state.browse.prompt = None;
            if let Some(deck_id) = choice {
                move_cards(state, &ids, deck_id);
            }
        },
    }
    .build()
}

fn note_type_choices(state: &AppState) -> Vec<&NoteModel> {
    state
        .models
        .iter()
        .filter(|model| model.id != 0 && !model.is_image_occlusion())
        .collect()
}

fn note_type_actions(state: &AppState, ids: Vec<Id>, choice: Option<Id>) -> El {
    PromptAction {
        style: prompt_actions_style(state),
        glyph: &CARD_BASIC,
        key: "browse-note-type-change",
        label: "Change",
        enabled: choice.is_some(),
        on_confirm: move |state: &mut AppState, _tx: &mut Tx| {
            state.browse.prompt = None;
            if let Some(model_id) = choice {
                change_note_types(state, &ids, model_id);
            }
        },
    }
    .build()
}

fn tag_key(state: &mut AppState, event: &KeyEvent) -> bool {
    if matches!(&event.key, Key::Backspace) {
        components::tags::pop(
            &state.browse.tag_input,
            &mut state.browse.tag_chips,
        )
    } else {
        false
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
    super::actions::TagEdit::new(ids, add, remove).apply(state);
}

fn edit_item(id: Id, note_id: Id) -> kit::MenuItem {
    menu::item("Edit", &PENCIL).key("browse-edit").on_select_tx(
        move |state: &mut AppState, tx: &mut Tx| {
            if state.edit_card(id, note_id) {
                tx.instant();
            }
        },
    )
}

fn suspend_item(ids: Vec<Id>, suspend: bool) -> kit::MenuItem {
    let (label, key, icon) = if suspend {
        ("Suspend", "browse-suspend", &PAUSE)
    } else {
        ("Unsuspend", "browse-unsuspend", &PLAY)
    };
    menu::toggle_item(menu::ToggleItem {
        label: label.into(),
        key,
        icon,
        handler: Box::new(move |state: &mut AppState, _tx: &mut Tx| {
            suspend_cards(state, &ids, suspend);
        }),
    })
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
    menu::toggle_item(menu::ToggleItem {
        label: label.into(),
        key,
        icon,
        handler: Box::new(move |state: &mut AppState, _tx: &mut Tx| {
            bury_cards(state, &ids, bury);
        }),
    })
    .help(if bury {
        "Hide them until tomorrow."
    } else {
        "Let them appear in study again."
    })
}

fn tags_item(ids: Vec<Id>) -> kit::MenuItem {
    menu::toggle_item(menu::ToggleItem {
        label: String::from("Edit tags"),
        key: "browse-edit-tags",
        icon: &TAG_THIN,
        handler: Box::new(move |state: &mut AppState, tx: &mut Tx| {
            let original = selection_tags(state, &ids);
            state.browse.tag_input.clear();
            state.browse.tag_chips.clone_from(&original);
            state.browse.prompt = Some(Prompt::Tags {
                ids: ids.clone(),
                original,
            });
            tx.focus("browse-tags-input", true);
        }),
    })
}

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
    menu::toggle_item(menu::ToggleItem {
        label: String::from("Move to deck"),
        key: "browse-move",
        icon: &DECK_BOOK,
        handler: Box::new(move |state: &mut AppState, _tx: &mut Tx| {
            state.browse.prompt = Some(Prompt::Deck {
                ids: ids.clone(),
                choice: None,
                open: false,
            });
        }),
    })
}

fn note_type_item(ids: Vec<Id>) -> kit::MenuItem {
    menu::toggle_item(menu::ToggleItem {
        label: String::from("Change note type"),
        key: "browse-note-type",
        icon: &CARD_BASIC,
        handler: Box::new(move |state: &mut AppState, _tx: &mut Tx| {
            state.browse.prompt = Some(Prompt::NoteType {
                ids: ids.clone(),
                choice: None,
                open: false,
            });
        }),
    })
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
