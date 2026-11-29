//! New-card form: deck and note type, fields, tags, preview, and occlusion.

mod actions;
mod occlusion;
mod widgets;

use std::collections::BTreeMap;

use ranki_model::{Id, NoteModel, StockModelKind};
use rune::{
    Cx, El, KeyEvent, TextEdit, Tx, col, el, row, text, tok::TextStyle,
};
use rune_kit as kit;

use crate::{
    app::{State as AppState, ToastKind, UiAction, View},
    card_view::Rendered,
    theme,
};

use self::{
    actions::{
        add_shortcuts, discard, reset_fields, save_note, update_preview,
        validation,
    },
    occlusion::{ColorTarget, Occlusion, occlusion_editor},
    widgets::{
        color_popup, deck_button, deck_popup, field_box, footer, model_tabs,
        note_tabs, preview_panel, tag_popup, tags_group,
    },
};

/// State owned by the add/edit card form.
#[expect(
    clippy::struct_excessive_bools,
    reason = "form flags mirror the old add state"
)]
pub struct State {
    pub deck_id: Option<Id>,
    pub model_index: usize,
    note_tab_rects: Vec<[f32; 4]>,
    note_tab_origin: [f32; 2],
    fields: Vec<TextEdit>,
    fallback_field: TextEdit,
    tags: TextEdit,
    tag_chips: Vec<String>,
    known_tags: Vec<String>,
    tag_suggestion: usize,
    tag_suggestions_dismissed: bool,
    tag_anchor: [f32; 4],
    errors: BTreeMap<String, String>,
    deck_filter: TextEdit,
    deck_picker: bool,
    deck_anchor: [f32; 4],
    color_hex: TextEdit,
    color_picker: Option<(ColorTarget, usize)>,
    color_anchors: [[f32; 4]; 2],
    occlusion: Occlusion,
    preview: Option<Preview>,
    edit: Option<(Id, Id)>,
    revision: u64,
}

/// Both halves of the live preview, rendered from the current fields.
#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub question: Rendered,
    pub answer: Rendered,
}

impl State {
    #[must_use]
    pub fn new() -> Self {
        Self {
            deck_id: None,
            model_index: 0,
            note_tab_rects: Vec::new(),
            note_tab_origin: [0.0; 2],
            fields: Vec::new(),
            fallback_field: TextEdit::default(),
            tags: TextEdit::default(),
            tag_chips: Vec::new(),
            known_tags: Vec::new(),
            tag_suggestion: 0,
            tag_suggestions_dismissed: false,
            tag_anchor: [0.0; 4],
            errors: BTreeMap::new(),
            deck_filter: TextEdit::default(),
            deck_picker: false,
            deck_anchor: [0.0; 4],
            color_hex: TextEdit::default(),
            color_picker: None,
            color_anchors: [[0.0; 4]; 2],
            occlusion: Occlusion::default(),
            preview: None,
            edit: None,
            revision: 0,
        }
    }

    /// The form, its toolbar, and the live preview.
    #[expect(
        clippy::too_many_lines,
        clippy::excessive_nesting,
        clippy::unused_self,
        reason = "one screen's layout reads top to bottom"
    )]
    pub fn view(&self, state: &AppState, cx: &Cx<AppState>) -> El {
        let theme = state.theme();
        let colors = state.colors();
        let style = theme::Style::new(colors, theme);
        let kit = state.kit();
        let motion = theme::motion(
            state
                .options
                .reduce_motion
                .unwrap_or_else(|| cx.is_reduced_motion()),
        );
        let pill_spring = motion.with_duration(motion.duration * 0.5);
        let add = &state.add;
        let model = state.models.get(add.model_index);
        let occlusion_mode = model.is_some_and(NoteModel::is_image_occlusion);
        let wide = !theme::is_mobile_width(state.width) && state.width >= 900.0;
        let tabs = note_tabs(&state.models);
        let title = add
            .edit
            .and_then(|_| {
                add.fields.iter().find_map(|field| {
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

        col()
            .key("add-scroll")
            .w_full()
            .h_full()
            .min_h(0.0)
            .scroll(rune::ScrollSpec::default())
            .px(theme::PAGE_X)
            .pt(if theme::is_mobile_width(state.width) {
                theme::SPACE_GUTTER + 2.0 * theme::SPACE_SECTION
            } else {
                theme::SPACE_GUTTER + theme::SPACE_SECTION
            })
            .on_key_preview(
                |s: &mut AppState, event: &KeyEvent, tx: &mut Tx| {
                    add_shortcuts(s, event, tx)
                },
            )
            .child(
                col()
                    .w_full()
                    .max_w(theme::ADD_CONTENT_WIDTH)
                    .instant_changes()
                    .child(
                        text(title)
                            .font(TextStyle::new(28.0, 700.0))
                            .color(colors.text),
                    )
                    .child(el().h(theme::SPACE_BLOCK))
                    .child(if theme::is_mobile_width(state.width) {
                        col()
                            .w_full()
                            .gap(theme::SPACE_GROUP)
                            .child(deck_button(state, &kit))
                            .child(model_tabs(state, &tabs, pill_spring))
                    } else {
                        row()
                            .w_full()
                            .gap(theme::SPACE_BLOCK)
                            .items_center()
                            .child(deck_button(state, &kit))
                            .child(model_tabs(state, &tabs, pill_spring))
                    })
                    .children(
                        add.errors
                            .get("deck")
                            .map(|error| validation(error, colors)),
                    )
                    .children(
                        add.errors
                            .get("model")
                            .map(|error| validation(error, colors)),
                    )
                    .child({
                        let mut form = if wide && !occlusion_mode {
                            row().w_full().gap(theme::ADD_GAP).items_start()
                        } else {
                            col().w_full().gap(theme::ADD_GAP)
                        };
                        let mut fields =
                            col().w_full().min_w(0.0).gap(theme::SPACE_BLOCK);
                        if occlusion_mode {
                            fields = fields.child(occlusion_editor(
                                state, &kit, style, colors,
                            ));
                        }
                        for (index, field_name) in state
                            .models
                            .get(add.model_index)
                            .map(|model| model.fields.clone())
                            .unwrap_or_default()
                            .into_iter()
                            .enumerate()
                            .filter(|(index, _)| !occlusion_mode || *index >= 2)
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
                        let editor = if wide && !occlusion_mode {
                            col()
                                .key("add-form-column")
                                .w(theme::ADD_FORM_WIDTH - 150.0)
                                .gap(theme::SPACE_BLOCK)
                        } else {
                            col()
                                .key("add-form-column")
                                .w_full()
                                .gap(theme::SPACE_BLOCK)
                        }
                        .child(fields)
                        .child(tags_group(state, &kit, colors));
                        form = form.child(editor);
                        if wide && !occlusion_mode {
                            form = form.child(
                                preview_panel(state, colors)
                                    .w(theme::PREVIEW_WIDTH),
                            );
                        } else {
                            form = form.child(preview_panel(state, colors));
                        }
                        el().mt(theme::SPACE_SECTION)
                            .instant_changes()
                            .child(form)
                    })
                    .child(footer(state, style, colors, add.edit.is_some())),
            )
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
        _cx: &mut Cx<AppState>,
        layer: &mut Vec<El>,
        kit: &kit::Kit,
    ) {
        if state.view == View::AddCard
            && let Some(popup) = tag_popup(state)
        {
            layer.push(popup);
        }
        if state.add.deck_picker || state.add.color_picker.is_some() {
            layer.push(
                el().key("add-popup-scrim")
                    .absolute(0.0, 0.0)
                    .w_full()
                    .h_full()
                    .on_background_press_tx(
                        |s: &mut AppState, _tx: &mut Tx| {
                            s.add.deck_picker = false;
                            s.add.color_picker = None;
                        },
                    ),
            );
        }
        if state.add.deck_picker {
            layer.push(deck_popup(state, kit));
        }
        if let Some((target, index)) = state.add.color_picker {
            layer.push(color_popup(state, kit, target, index));
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    /// Keeps the collection timestamp in step with a note write.
    pub(crate) fn record_local_write(&mut self) {
        self.collection_modified = self
            .store
            .collection_modified()
            .unwrap_or(self.collection_modified);
    }
}

/// Focuses the first field shown by the form.
fn focus_first_field(state: &mut AppState) {
    let fields = &mut state.add.fields;
    for field in fields.iter_mut() {
        field.focused = false;
    }
    let first = if state
        .models
        .get(state.add.model_index)
        .is_some_and(NoteModel::is_image_occlusion)
    {
        2
    } else {
        0
    };
    let index = if fields.len() > first { first } else { 0 };
    if let Some(field) = fields.get_mut(index) {
        field.focused = true;
    }
}
/// Refreshes the cached options for the form and seeds its fields.
pub fn refresh(state: &mut AppState) {
    refresh_with(state, true);
}

fn refresh_with(state: &mut AppState, select_first: bool) {
    for kind in StockModelKind::ALL {
        if !state
            .models
            .iter()
            .any(|model| StockModelKind::of(model) == Some(kind))
        {
            state.models.push(kind.definition());
        }
    }
    // The form opens on the first tab, whichever list slot that model holds.
    if select_first
        && state.add.edit.is_none()
        && let Some((_, index)) = widgets::note_tabs(&state.models).first()
    {
        state.add.model_index = *index;
    }
    if state.add.deck_id.is_none() {
        state.add.deck_id = state
            .selected
            .filter(|id| state.decks.iter().any(|deck| deck.id == *id))
            .or_else(|| state.decks.first().map(|deck| deck.id));
    }
    if let Ok(tags) = state.store.tags() {
        state.add.known_tags = tags;
    }
    reset_fields(state);
    update_preview(state);
    focus_first_field(state);
}
/// Loads an existing note into the add/edit form.
#[expect(
    clippy::too_many_arguments,
    reason = "module contract fixed by app.rs"
)]
pub fn edit_note(state: &mut AppState, card_id: Id, note_id: Id, tx: &mut Tx) {
    let Ok(Some(card)) = state.store.card(card_id) else {
        state.toast(ToastKind::Error, "Could not load card");
        return;
    };
    let Ok(Some(note)) = state.store.note(note_id) else {
        state.toast(ToastKind::Error, "Could not load note");
        return;
    };
    let Some(index) = state
        .models
        .iter()
        .position(|model| model.id == note.model_id)
    else {
        state
            .toast(ToastKind::Error, "This note type is not in the collection");
        return;
    };
    if state
        .models
        .get(index)
        .is_some_and(NoteModel::is_image_occlusion)
    {
        state.toast(
            ToastKind::Error,
            "Image occlusion cards cannot be edited here",
        );
        return;
    }
    discard(state);
    state.add.edit = Some((card_id, note_id));
    state.add.model_index = index;
    state.add.deck_id = Some(card.deck_id);
    state.add.tag_chips.clone_from(&note.tags);
    state.add.tags.replace_text(String::new());
    state.previous_view = View::Browse;
    state.view = View::AddCard;
    state.options.ui_state.view = View::AddCard.into();
    state.options.ui_state.previous_view = View::Browse.into();
    state.persist_ui();
    reset_fields(state);
    for (field, value) in state.add.fields.iter_mut().zip(note.fields.iter()) {
        field.replace_text(value.clone());
        field.set_caret(field.text.len());
    }
    update_preview(state);
    focus_first_field(state);
    tx.instant();
}

/// Routes the form's actions.
#[expect(
    clippy::needless_pass_by_value,
    clippy::wildcard_enum_match_arm,
    reason = "module contract takes the shared action enum"
)]
pub fn handle(state: &mut AppState, action: UiAction, tx: &mut Tx) {
    match action {
        UiAction::SaveNote => save_note(state, tx),
        UiAction::CancelAdd => {
            discard(state);
            state.view = if state.previous_view == View::AddCard {
                View::Decks
            } else {
                state.previous_view
            };
            state.persist_ui();
            tx.instant();
        }
        _ => {}
    }
}
