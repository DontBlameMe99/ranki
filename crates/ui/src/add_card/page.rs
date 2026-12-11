//! Card-form page: header, field column, preview rail, save bar, and pickers.

use ranki_model::NoteModel;
use rune::{Cx, El, KeyEvent, TextCase, Tx, col, el, row, text};
use rune_kit::{self as kit, ScrollBar, ScrollBarStyle};

use crate::{
    app::{Action, State as AppState, UiAction, View, keymap},
    components, icons,
    theme::{self, Bordered},
};

use super::State;
use super::actions::{add_shortcuts, handle};
use super::color::color_popup;
use super::deck_picker::{deck_button, deck_popup};
use super::fields::field_box;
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

impl State {
    /// The form, its toolbar, and the live preview.
    #[expect(
        clippy::too_many_lines,
        clippy::excessive_nesting,
        clippy::unused_self,
        reason = "one screen's layout reads top to bottom"
    )]
    pub fn view(&self, state: &AppState) -> El {
        let theme = state.theme();
        let colors = state.colors();
        let style = theme::Style::new(colors, theme);
        let kit = state.kit();
        let add = &state.add;
        let model = state.models.get(add.model_index);
        let occlusion_mode = model.is_some_and(NoteModel::is_image_occlusion);
        let mobile = theme::is_mobile_width(state.width);
        let nav_width = state.nav.width(state);
        let content_width = if mobile {
            state.width - 2.0 * s::NARROW_X.px()
        } else {
            theme::page_width(state.width, nav_width)
        }
        .min(s::PAGE_MAX_WIDTH);
        let wide = !mobile && content_width >= s::NARROW_WIDTH;
        let form_width = if wide && !occlusion_mode {
            content_width - s::PREVIEW_W - s::PAGE_GAP.px()
        } else {
            content_width
        };
        let tabs = note_tabs(&state.models);
        // An occlusion note leads with the markers and the picture, so its
        // title comes from the fields the form shows.
        let first_title_field = if occlusion_mode { 2 } else { 0 };
        let title = add
            .edit
            .and_then(|_| {
                add.fields.iter().skip(first_title_field).find_map(|field| {
                    let name = field.text.trim();
                    (!name.is_empty()).then(|| name.to_owned())
                })
            })
            .unwrap_or_else(|| {
                if add.edit.is_some() {
                    "Edit card".to_owned()
                } else {
                    "New card".to_owned()
                }
            });

        // The title and the deck button share the row: the title keeps half of
        // it, or all of it once the button has to wrap below.
        let title_half = (content_width - s::HEADER_GAP.px()) / 2.0;
        let title_max = if title_half + s::HEADER_GAP.px() + s::DECK_MIN_W
            <= content_width
        {
            title_half
        } else {
            content_width
        };
        let header = row()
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
            .child(deck_button(state, &kit));

        let mut page = col()
            .key("add-page")
            .w_full()
            .max_w(s::PAGE_MAX_WIDTH)
            .gap_by(s::PAGE_GAP)
            .pad_b(if mobile {
                s::NARROW_BOTTOM
            } else {
                s::PAGE_BOTTOM
            })
            .child(header);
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
                .child(note_cards(state, &kit, &tabs, content_width)),
        );

        if occlusion_mode {
            let mut header = col().min_w(0.0).gap_by(s::LOWER_GAP);
            let mut extra = col().min_w(0.0).gap_by(s::LOWER_GAP);
            for (index, field_name) in state
                .models
                .get(add.model_index)
                .map(|model| model.fields.clone())
                .unwrap_or_default()
                .into_iter()
                .enumerate()
                .filter(|(index, _)| *index == 2 || *index == 3)
            {
                let box_el = field_box(state, &kit, colors, index, &field_name);
                if index == 2 {
                    header = header.child(box_el);
                } else {
                    extra = extra.child(box_el);
                }
            }
            header = header.child(tags_group(state, &kit, colors));
            if let Some(error) = add.errors.get("fields") {
                extra = extra.child(validation(error, colors));
            }
            let lower = if wide {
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
            let editor = occlusion_editor(state, &kit, style, colors);
            page = page.child(editor).child(lower);
        } else {
            let mut fields = col().w_full().min_w(0.0).gap_by(s::LOWER_GAP);
            for (index, field_name) in state
                .models
                .get(add.model_index)
                .map(|model| model.fields.clone())
                .unwrap_or_default()
                .into_iter()
                .enumerate()
            {
                fields = fields.child(field_box(
                    state,
                    &kit,
                    colors,
                    index,
                    &field_name,
                ));
            }
            if let Some(error) = add.errors.get("fields") {
                fields = fields.child(validation(error, colors));
            }
            let editor = col()
                .key("add-form-column")
                .gap_by(s::LOWER_GAP)
                .child(fields)
                .child(tags_group(state, &kit, colors));
            let body = if wide {
                row()
                    .w_full()
                    .gap_by(s::PAGE_GAP)
                    .items_start()
                    .child(editor.w(form_width))
                    .child(
                        preview_panel(state, colors, s::PREVIEW_W)
                            .margin_t(s::FIELD_LABEL_OFFSET),
                    )
            } else {
                col()
                    .w_full()
                    .gap_by(s::PAGE_GAP)
                    .child(editor.w_full())
                    .child(preview_panel(state, colors, content_width))
            };
            page = page.child(body);
        }

        col()
            .key("add-scroll")
            .w_full()
            .h_full()
            .fill(colors.mantle)
            .min_h(0.0)
            .scroll(rune::ScrollSpec::default())
            .pad_x(if mobile { s::NARROW_X } else { s::PAGE_X })
            .pad_t(if mobile { s::NARROW_TOP } else { s::PAGE_TOP })
            .on_key_preview(
                |s: &mut AppState, event: &KeyEvent, tx: &mut Tx| {
                    add_shortcuts(s, event, tx)
                },
            )
            .child(page.child(footer(
                state,
                style,
                add.edit.is_some(),
                state.width,
            )))
            .scroll_bar_styled(ScrollBarStyle::from_kit(&kit))
    }

    /// Deck picker and color picker surfaces.
    #[expect(
        clippy::unused_self,
        clippy::too_many_arguments,
        clippy::excessive_nesting,
        reason = "module contract fixed by app.rs"
    )]
    pub fn overlays(
        &self,
        state: &AppState,
        cx: &Cx<AppState>,
        layer: &mut Vec<El>,
        kit: &kit::Kit,
    ) {
        if state.view == View::AddCard
            && let Some(popup) = tag_popup(state)
        {
            layer.push(popup);
        }
        if state.add.deck_picker
            || state.add.color_picker.is_some()
            || state.add.link_picker.is_some()
        {
            layer.push(components::popup_backdrop(
                "add-popup-backdrop",
                |s: &mut AppState| {
                    s.add.deck_picker = false;
                    s.add.color_picker = None;
                    s.add.link_picker = None;
                },
            ));
        }
        if state.add.deck_picker {
            layer.push(deck_popup(state, kit));
        }
        if state.add.color_picker.is_some() || state.add.link_picker.is_some() {
            // The layer sits in the band the soft keyboard leaves, so the
            // picker must fit that band rather than the whole window.
            let bottom = cx
                .layout("root")
                .map_or(state.height, |rect| rect[1] + rect[3]);
            if let Some((target, index)) = state.add.color_picker {
                layer.push(color_popup(state, kit, target, index, bottom));
            }
            if let Some(index) = state.add.link_picker {
                layer.push(link_popup(state, kit, index, bottom));
            }
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the footer takes the window state, its style, the edit mode, and width"
)]
pub(super) fn footer(
    state: &AppState,
    style: theme::Style,
    editing: bool,
    width: f32,
) -> El {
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
                    handle(s, UiAction::SaveNote, tx);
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
