use ranki_model::NoteModel;
use rune::{Cx, El, KeyEvent, TextCase, Tx, col, el, row, text};
use rune_kit::{ScrollBar, ScrollBarStyle};

use crate::{
    app::{Action, State as AppState, UiAction, View, keymap},
    components, icons,
    theme::{self, Bordered},
};

use super::State;
use super::actions::{add_shortcuts, handle};
use super::deck_picker::{deck_overlay, deck_trigger};
use super::fields::FieldBox;
use super::link::link_popup;
use super::markup::accent_keycap;
use super::note_types::{note_cards, note_tabs};
use super::occlusion_view::occlusion_editor;
use super::preview::preview_panel;
use super::save::validation;
use super::style as s;
use super::tags::{tag_popup, tags_group};
use crate::theme::Pad;
use crate::theme::Space;

struct AddPage<'a> {
    state: &'a AppState,
    style: theme::Style,
    colors: theme::Palette,
    kit: rune_kit::Kit,
    content_width: f32,
    form_width: f32,
}

impl<'a> AddPage<'a> {
    fn new(state: &'a AppState) -> Self {
        let style = theme::Style::new(state.colors(), state.theme());
        let mobile = theme::is_mobile_width(state.width);
        let nav_width = state.nav.width(state);
        let content_width = if mobile {
            state.width - 2.0 * s::NARROW_X.px()
        } else {
            theme::page_width(state.width, nav_width)
        }
        .min(s::PAGE_MAX_WIDTH);
        let occlusion_mode = state
            .models
            .get(state.add.model_index)
            .is_some_and(NoteModel::is_image_occlusion);
        let wide = !mobile && content_width >= s::NARROW_WIDTH;
        let form_width = if wide && !occlusion_mode {
            content_width - s::PREVIEW_W - s::PAGE_GAP.px()
        } else {
            content_width
        };
        Self {
            state,
            style,
            colors: style.colors,
            kit: state.kit(),
            content_width,
            form_width,
        }
    }

    const fn mobile(&self) -> bool {
        theme::is_mobile_width(self.state.width)
    }

    fn wide(&self) -> bool {
        !self.mobile() && self.content_width >= s::NARROW_WIDTH
    }

    fn title(&self, add: &super::State) -> String {
        let occlusion_mode = self
            .state
            .models
            .get(add.model_index)
            .is_some_and(NoteModel::is_image_occlusion);
        let first_title_field = if occlusion_mode { 2 } else { 0 };
        let title = add
            .fields
            .iter()
            .skip(first_title_field)
            .map(|field| field.text.trim())
            .find(|name| !name.is_empty())
            .map(str::to_owned);
        match title {
            Some(found) => found,
            None if add.edit.is_some() => "Edit card".to_owned(),
            None => "New card".to_owned(),
        }
    }

    fn header(&self, add: &super::State) -> El {
        let colors = self.colors;
        let title = self.title(add);
        let title_half = (self.content_width - s::HEADER_GAP.px()) / 2.0;
        let title_max = if title_half + s::HEADER_GAP.px() + s::DECK_MIN_W
            <= self.content_width
        {
            title_half
        } else {
            self.content_width
        };
        row()
            .key("add-header")
            .w_full()
            .items_center()
            .gap_by(s::HEADER_GAP)
            .justify_between()
            .flex_wrap()
            .child(
                text(title.clone())
                    .key("add-title")
                    .font(s::title())
                    .color(colors.text)
                    .truncate()
                    .help_when_truncated(title)
                    .max_w(title_max),
            )
            .child(deck_trigger(self.state, &self.kit))
    }

    fn field(&self, index: usize, name: &str) -> El {
        FieldBox {
            state: self.state,
            kit: &self.kit,
            colors: self.colors,
            index,
            name,
        }
        .build()
    }

    fn occlusion_sections(&self, add: &super::State) -> (El, El) {
        let mut header = col().min_w(0.0).gap_by(s::LOWER_GAP);
        let mut extra = col().min_w(0.0).gap_by(s::LOWER_GAP);
        let names = self
            .state
            .models
            .get(add.model_index)
            .map(|model| model.fields.clone())
            .unwrap_or_default();
        if let Some(name) = names.get(2) {
            header = header.child(self.field(2, name));
        }
        if let Some(name) = names.get(3) {
            extra = extra.child(self.field(3, name));
        }
        header = header.child(tags_group(self.state, &self.kit, self.colors));
        if let Some(error) = add.errors.get("fields") {
            extra = extra.child(validation(error, self.colors));
        }
        (header, extra)
    }

    fn occlusion_body(&self, add: &super::State) -> El {
        let (header, extra) = self.occlusion_sections(add);
        let lower = if self.wide() {
            el().key("add-occlusion-lower")
                .w_full()
                .equal_columns(2)
                .gap_by(s::LOWER_GAP)
                .items_start()
                .child(header.grid_cell(0))
                .child(extra.grid_cell(1))
        } else {
            col()
                .w_full()
                .gap_by(s::LOWER_GAP)
                .child(header)
                .child(extra)
        };
        let editor = occlusion_editor(self.state);
        col().w_full().child(editor).child(lower)
    }

    fn fields_body(&self, add: &super::State) -> El {
        let names = self
            .state
            .models
            .get(add.model_index)
            .map(|model| model.fields.clone())
            .unwrap_or_default();
        let mut fields = col().w_full().min_w(0.0).gap_by(s::LOWER_GAP);
        for (index, field_name) in names.into_iter().enumerate() {
            fields = fields.child(self.field(index, &field_name));
        }
        if let Some(error) = add.errors.get("fields") {
            fields = fields.child(validation(error, self.colors));
        }
        let editor = col()
            .key("add-form-column")
            .gap_by(s::LOWER_GAP)
            .child(fields)
            .child(tags_group(self.state, &self.kit, self.colors));
        if self.wide() {
            row()
                .w_full()
                .gap_by(s::PAGE_GAP)
                .items_start()
                .child(editor.w(self.form_width))
                .child(
                    preview_panel(self.state, self.colors, s::PREVIEW_W)
                        .margin_t(s::FIELD_LABEL_OFFSET),
                )
        } else {
            col()
                .w_full()
                .gap_by(s::PAGE_GAP)
                .child(editor.w_full())
                .child(preview_panel(
                    self.state,
                    self.colors,
                    self.content_width,
                ))
        }
    }

    fn render(&self) -> El {
        let state = self.state;
        let add = &state.add;
        let colors = self.colors;
        let tabs = note_tabs(&state.models);
        let occlusion_mode = state
            .models
            .get(add.model_index)
            .is_some_and(NoteModel::is_image_occlusion);
        let mut page = col()
            .key("add-page")
            .w_full()
            .max_w(s::PAGE_MAX_WIDTH)
            .gap_by(s::PAGE_GAP)
            .pad_b(if self.mobile() {
                s::NARROW_BOTTOM
            } else {
                s::PAGE_BOTTOM
            })
            .child(self.header(add));
        if let Some(error) = add.errors.get("deck") {
            page = page.child(validation(error, colors));
        }
        if let Some(error) = add.errors.get("model") {
            page = page.child(validation(error, colors));
        }
        page = page.child(
            col()
                .w_full()
                .gap_by(s::SECTION_GAP)
                .child(
                    text("Card type")
                        .font(s::section())
                        .text_case(TextCase::Uppercase)
                        .color(colors.subtext),
                )
                .child(note_cards(state, &tabs, self.content_width)),
        );
        page = page.child(if occlusion_mode {
            self.occlusion_body(add)
        } else {
            self.fields_body(add)
        });
        col()
            .key("add-scroll")
            .w_full()
            .h_full()
            .fill(colors.mantle)
            .min_h(0.0)
            .scroll(rune::ScrollSpec::default())
            .pad_x(if self.mobile() {
                s::NARROW_X
            } else {
                s::PAGE_X
            })
            .pad_t(if self.mobile() {
                s::NARROW_TOP
            } else {
                s::PAGE_TOP
            })
            .on_key_preview(
                |s: &mut AppState, event: &KeyEvent, tx: &mut Tx| {
                    add_shortcuts(s, event, tx)
                },
            )
            .child(page.child(footer(state, self.style)))
            .scroll_bar_styled(ScrollBarStyle::from_kit(&self.kit))
    }
}

fn close_popups(state: &mut AppState) {
    state.add.deck_combo.close();
    state.add.color_picker = None;
    state.add.link_picker = None;
}

impl State {
    pub fn view(state: &AppState) -> El {
        AddPage::new(state).render()
    }

    pub fn overlays(state: &AppState, cx: &Cx<AppState>, layer: &mut Vec<El>) {
        let kit = state.kit();
        if state.view == View::AddCard
            && let Some(popup) = tag_popup(state)
        {
            layer.push(popup);
        }
        if state.add.color_picker.is_some() || state.add.link_picker.is_some() {
            layer.push(components::popup_backdrop(
                "add-popup-backdrop",
                close_popups,
            ));
        }
        deck_overlay(state, &kit, layer);
        let bottom = cx
            .layout("root")
            .map_or(state.height, |rect| rect[1] + rect[3]);
        if let Some(popup) = state.color_popup(&kit, bottom) {
            layer.push(popup);
        }
        if let Some(popup) = link_popup(state, &kit, bottom) {
            layer.push(popup);
        }
    }
}

pub(super) fn footer(state: &AppState, style: theme::Style) -> El {
    let editing = state.add.edit.is_some();
    let width = state.width;
    let colors = style.colors;
    let hints = !theme::is_mobile_width(width);
    row()
        .key("add-footer")
        .pad_t(s::FOOTER_PAD_TOP)
        .rim_on(theme::Edge::Top, colors.surface0)
        .w_full()
        .gap_by(Space::BLOCK)
        .flex_wrap()
        .items_center()
        .child(el().grow(1.0))
        .child(components::interaction(
            components::shades(components::Tone::Primary, style),
            row()
                .key("add-save")
                .role("button")
                .label("Add card")
                .min_h(s::PRIMARY_H)
                .pad_x(s::PRIMARY_PAD_X)
                .gap_by(Space::GROUP)
                .items_center()
                .rounded(theme::Rounding::Control)
                .fill(colors.mauve)
                .color(style.ink())
                .cursor(rune::Cursor::Pointer)
                .on_press_tx(|s: &mut AppState, tx: &mut Tx| {
                    handle(s, &UiAction::SaveNote, tx);
                })
                .child(components::icon(&icons::PLUS_THIN, 20.0, style.ink()))
                .child(
                    text(if editing { "Save" } else { "Add card" })
                        .font(s::type_title())
                        .color(style.ink()),
                )
                .children(
                    hints
                        .then(|| keymap::hint(state, Action::SaveNote))
                        .filter(|key| !key.is_empty())
                        .map(|key| accent_keycap(colors, key)),
                ),
        ))
}
