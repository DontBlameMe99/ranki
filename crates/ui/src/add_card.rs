//! New-card form: deck and note type, fields, tags, preview, and occlusion.

mod actions;
mod occlusion;
mod scene_image;
mod style;
mod widgets;

use std::{collections::BTreeMap, fs};

use ranki_model::{
    Id, NoteModel, StockModelKind,
    occlusion::{MaskShape, NormalizedRect, OcclusionMask},
};
use rune::{Cx, El, KeyEvent, TextCase, TextEdit, Tx, col, el, row, text};
use rune_kit::{self as kit, ScrollBar, ScrollBarStyle};

use crate::{
    app::{State as AppState, ToastKind, UiAction, View},
    card_view::Rendered,
    theme,
};

use self::style as s;
use self::{
    actions::{
        add_shortcuts, discard, reset_fields, save_note, update_preview,
        validation,
    },
    occlusion::{ColorTarget, Occlusion, occlusion_editor},
    widgets::{
        color_popup, deck_button, deck_popup, field_box, footer, note_cards,
        note_tabs, preview_panel, tag_popup, tags_group,
    },
};

const SCENE_IMAGE: &str = "memory-hierarchy.png";

/// State owned by the add/edit card form.
#[expect(
    clippy::struct_excessive_bools,
    reason = "form flags mirror the old add state"
)]
pub struct State {
    pub deck_id: Option<Id>,
    pub model_index: usize,
    fields: Vec<TextEdit>,
    /// The syntax this draft's text is written in, when it came from storage.
    loaded_syntax: Option<ranki_model::MathSyntax>,
    loaded_fields: Vec<ranki_math::LoadedField>,
    fallback_field: TextEdit,
    tags: TextEdit,
    tag_chips: Vec<String>,
    known_tags: Vec<String>,
    tag_suggestion: usize,
    tag_suggestions_dismissed: bool,
    tag_anchor: [f32; 4],
    pub errors: BTreeMap<String, String>,
    deck_filter: TextEdit,
    deck_picker: bool,
    deck_anchor: [f32; 4],
    color_hex: TextEdit,
    color_picker: Option<(ColorTarget, usize)>,
    color_anchors: [[f32; 4]; 2],
    occlusion: Occlusion,
    preview: Option<Preview>,
    edit: Option<(Id, Id)>,
    session_active: bool,
    revision: u64,
}

/// Both halves of the live preview, rendered from the current fields.
#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub question: Rendered,
    pub answer: Rendered,
}

impl State {
    /// Math syntax this draft is written in.
    ///
    /// A draft loaded from storage keeps the syntax its text was converted to,
    /// even if the setting changes while the draft is open.
    #[must_use]
    pub fn draft_syntax(
        &self,
        configured: ranki_model::MathSyntax,
    ) -> ranki_model::MathSyntax {
        self.loaded_syntax.unwrap_or(configured)
    }

    #[must_use]
    pub fn new() -> Self {
        Self {
            deck_id: None,
            model_index: 0,
            fields: Vec::new(),
            loaded_syntax: None,
            loaded_fields: Vec::new(),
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
            session_active: false,
            revision: 0,
        }
    }

    /// The parts of an unfinished note that survive a restart.
    pub(crate) fn draft(&self) -> ranki_model::AddCardUi {
        ranki_model::AddCardUi {
            deck: self.deck_id,
            model_index: self.model_index,
            fields: self
                .fields
                .iter()
                .map(|field| field.text.clone())
                .collect(),
            tags: self.tags.text.clone(),
            deck_filter: self.deck_filter.text.clone(),
            tag_chips: self.tag_chips.clone(),
            color_hex: self.color_hex.text.clone(),
        }
    }

    pub(crate) fn restore_draft(&mut self, draft: &ranki_model::AddCardUi) {
        self.deck_id = draft.deck;
        self.model_index = draft.model_index;
        self.fields = draft
            .fields
            .iter()
            .map(|text| TextEdit::new(text.clone()))
            .collect();
        self.tags = TextEdit::new(draft.tags.clone());
        self.deck_filter = TextEdit::new(draft.deck_filter.clone());
        self.tag_chips.clone_from(&draft.tag_chips);
        self.color_hex = TextEdit::new(draft.color_hex.clone());
    }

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
        let nav_width = theme::nav_width(
            state
                .nav
                .width
                .or(state.options.ui_state.nav_width)
                .unwrap_or(theme::NAV_WIDTH),
        );
        let content_width = if mobile {
            state.width - 2.0 * s::NARROW_X
        } else {
            theme::page_width(state.width, nav_width)
        };
        let wide = !mobile && content_width >= s::NARROW_WIDTH;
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

        let header = row()
            .key("add-header")
            .w_full()
            .items_center()
            .gap(s::HEADER_GAP)
            .justify_between()
            .flex_wrap()
            .child(text(title).font(s::title()).color(colors.text))
            .child(deck_button(state, &kit));

        let mut page = col()
            .key("add-page")
            .w_full()
            .max_w(s::PAGE_MAX_WIDTH)
            .gap(s::PAGE_GAP)
            .pb(if mobile {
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
                .gap(s::SECTION_GAP)
                .child(
                    text("Card type")
                        .font(s::section())
                        .text_case(TextCase::Uppercase)
                        .color(colors.subtext),
                )
                .child(note_cards(state, &kit, &tabs, content_width)),
        );

        if occlusion_mode {
            let lower_width = (content_width - s::LOWER_GAP) / 2.0;
            let field_width = if wide { lower_width } else { content_width };
            let mut header = col().w(field_width).gap(s::LOWER_GAP);
            let mut extra = col().w(field_width).gap(s::LOWER_GAP);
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
                    .gap(s::LOWER_GAP)
                    .items_start()
                    .child(header.grid_cell(0))
                    .child(extra.grid_cell(1))
            } else {
                col().w_full().gap(s::LOWER_GAP).child(header).child(extra)
            };
            let editor = occlusion_editor(state, &kit, style, colors);
            page = page.child(editor).child(lower);
        } else {
            let mut fields = col().w_full().min_w(0.0).gap(s::LOWER_GAP);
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
                .gap(s::LOWER_GAP)
                .child(fields)
                .child(tags_group(state, &kit, colors));
            let body = if wide {
                row()
                    .w_full()
                    .gap(s::PAGE_GAP)
                    .items_start()
                    .child(editor.w(content_width - s::PREVIEW_W - s::PAGE_GAP))
                    .child(preview_panel(state, colors, s::PREVIEW_W))
            } else {
                col()
                    .w_full()
                    .gap(s::PAGE_GAP)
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
            .px(if mobile { s::NARROW_X } else { s::PAGE_X })
            .pt(if mobile { s::NARROW_TOP } else { s::PAGE_TOP })
            .on_key_preview(
                |s: &mut AppState, event: &KeyEvent, tx: &mut Tx| {
                    add_shortcuts(s, event, tx)
                },
            )
            .child(page.child(footer(state, style, colors, add.edit.is_some())))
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

/// Holds the collection connection open for one visit to the form.
fn begin_session(state: &mut AppState) {
    if state.add.session_active {
        return;
    }
    match state.store.begin_session() {
        Ok(()) => state.add.session_active = true,
        Err(error) => state.toast(
            ToastKind::Error,
            format!("Could not start card session: {error}"),
        ),
    }
}

/// Releases the form's session so later store calls open per call.
pub fn end_session(state: &mut AppState) {
    if !state.add.session_active {
        return;
    }
    state.add.session_active = false;
    state.store.end_session();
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
    begin_session(state);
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
    // Keep a restored model tab; otherwise open on the first tab.
    let tabs = widgets::note_tabs(&state.models);
    if select_first
        && state.add.edit.is_none()
        && !tabs
            .iter()
            .any(|(_, index)| *index == state.add.model_index)
        && let Some((_, index)) = tabs.first()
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

/// Seeds the cloze example used by the reference artboard and headless scene.
pub fn seed_cloze_scene(state: &mut AppState) {
    if let Some((index, _)) =
        state.models.iter().enumerate().find(|(_, model)| {
            StockModelKind::of(model) == Some(StockModelKind::Cloze)
        })
    {
        state.add.model_index = index;
    }
    if let Some(deck) = state
        .decks
        .iter()
        .find(|deck| deck.name.contains("spanish"))
    {
        state.add.deck_id = Some(deck.id);
    }
    if let Some(field) = state.add.fields.first_mut() {
        field.replace_text(
            "In Spanish, 3 is written {{c1::tres}} and 4 is written {{c2::cuatro}}."
                .to_owned(),
        );
    }
    state.add.tag_chips = vec!["numbers".to_owned()];
    update_preview(state);
}

/// Seeds a Typst math draft for the reference artboard and headless scene.
pub fn seed_typst_scene(state: &mut AppState) {
    if let Some((index, _)) =
        state.models.iter().enumerate().find(|(_, model)| {
            StockModelKind::of(model) == Some(StockModelKind::Basic)
        })
    {
        state.add.model_index = index;
    }
    if let Some(deck) = state
        .decks
        .iter()
        .find(|deck| deck.name.contains("spanish"))
    {
        state.add.deck_id = Some(deck.id);
    }
    reset_fields(state);
    if let Some(field) = state.add.fields.first_mut() {
        field.replace_text(
            "Pythagoras: $x^2 + y^2 = z^2$ for right triangles.".to_owned(),
        );
    }
    if let Some(field) = state.add.fields.get_mut(1) {
        field.replace_text("Angles: $ alpha + beta = gamma $".to_owned());
    }
    state.add.tag_chips = vec!["math".to_owned()];
    update_preview(state);
}

/// Seeds a Typst draft whose math never closes, to show the field error.
pub fn seed_typst_error_scene(state: &mut AppState) {
    seed_typst_scene(state);
    if let Some(field) = state.add.fields.first_mut() {
        field.replace_text(
            "Pythagoras: $x^2 + y^2 = z^2 for right triangles.".to_owned(),
        );
    }
    update_preview(state);
}

/// Seeds the image-occlusion example used by the reference artboard.
pub fn seed_occlusion_scene(state: &mut AppState) {
    if let Some((index, _)) =
        state.models.iter().enumerate().find(|(_, model)| {
            StockModelKind::of(model) == Some(StockModelKind::ImageOcclusion)
        })
    {
        state.add.model_index = index;
    }
    if let Some(deck) = state
        .decks
        .iter()
        .find(|deck| deck.name.ends_with("electrical_engineering"))
    {
        let id = deck.id;
        state.selected = Some(id);
        state.add.deck_id = Some(id);
    }
    reset_fields(state);
    if let Some(field) = state.add.fields.get_mut(2) {
        field.replace_text("Shown above the image on every card".to_owned());
    }
    if let Some(field) = state.add.fields.get_mut(3) {
        field.replace_text("Notes shown after the answer".to_owned());
    }
    let media_dir = &state.options.paths.media_dir;
    if let Err(error) = fs::create_dir_all(media_dir) {
        eprintln!("ranki: cannot create media directory: {error}");
    } else {
        let path = media_dir.join(SCENE_IMAGE);
        if !path.exists()
            && let Err(error) = fs::write(&path, scene_image::BYTES)
        {
            eprintln!("ranki: cannot seed scene image: {error}");
        }
    }
    let occlusion = &mut state.add.occlusion;
    occlusion.image = Some(SCENE_IMAGE.to_owned());
    occlusion.image_size = Some((720.0, 340.0));
    occlusion.masks = [223.0, 393.0, 563.0]
        .into_iter()
        .map(|x| OcclusionMask {
            shape: MaskShape::Rect,
            rect: NormalizedRect {
                left: x / 720.0,
                top: 236.0 / 340.0,
                width: 104.0 / 720.0,
                height: 36.0 / 340.0,
            },
        })
        .collect();
    occlusion.selected = Some(1);
    state.add.tag_chips = vec!["hardware".to_owned()];
    update_preview(state);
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
    begin_session(state);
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
    state.add.loaded_syntax = Some(state.options.math_syntax);
    state.add.loaded_fields =
        ranki_math::to_editor(state.options.math_syntax, &note.fields);
    for (field, loaded) in state
        .add
        .fields
        .iter_mut()
        .zip(state.add.loaded_fields.iter())
    {
        field.replace_text(loaded.editor.clone());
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
