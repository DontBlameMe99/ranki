use ranki_model::{Id, NoteModel, StockModelKind};

use crate::app::{State as AppState, ToastKind, View};

use super::fields::reset_fields;
use super::preview::update_preview;

fn begin_session(state: &mut AppState) {
    state.ui_add_card_open_begin_session();
}

pub fn end_session(state: &mut AppState) {
    state.ui_add_card_open_end_session();
}

fn focus_first_field(state: &mut AppState) {
    state.ui_add_card_open_focus_first_field();
}

pub(super) fn list_stock_models(state: &mut AppState) {
    state.ui_add_card_open_list_stock_models();
}

fn load_known_tags(state: &mut AppState) {
    state.ui_add_card_open_load_known_tags();
}

pub fn refresh(state: &mut AppState) {
    state.ui_add_card_open_refresh();
}

const fn short_name(kind: StockModelKind) -> &'static str {
    match kind {
        StockModelKind::Basic => "Basic",
        StockModelKind::BasicAndReversed => "Basic + reversed",
        StockModelKind::BasicOptionalReversed => "Optional reversed",
        StockModelKind::BasicTyping => "Type the answer",
        StockModelKind::Cloze => "Cloze",
        StockModelKind::ImageOcclusion => "Image occlusion",
    }
}

pub(super) fn note_tabs(models: &[NoteModel]) -> Vec<(String, usize)> {
    let mut tabs: Vec<(String, usize)> = StockModelKind::ALL
        .iter()
        .filter_map(|kind| {
            let (index, model) = models
                .iter()
                .enumerate()
                .filter(|(_, model)| StockModelKind::of(model) == Some(*kind))
                .min_by_key(|(_, model)| tab_rank(model, *kind))?;
            let label = if model.id == 0 {
                short_name(*kind).to_owned()
            } else {
                model.name.clone()
            };
            Some((label, index))
        })
        .collect();
    for (index, model) in models.iter().enumerate() {
        if !tabs.iter().any(|(_, chosen)| *chosen == index) {
            tabs.push((model.name.clone(), index));
        }
    }
    tabs
}

fn tab_rank(model: &NoteModel, kind: StockModelKind) -> (bool, bool) {
    (
        model.id == 0,
        StockModelKind::from_name(&model.name) != Some(kind),
    )
}

fn stock_tab_index(
    models: &[NoteModel],
    tabs: &[(String, usize)],
    kind: StockModelKind,
) -> Option<usize> {
    tabs.iter()
        .find(|(_, index)| {
            models.get(*index).is_some_and(|model| {
                model.id > 0 && StockModelKind::of(model) == Some(kind)
            })
        })
        .map(|(_, index)| *index)
}

pub fn sync_model_index(state: &mut AppState) {
    state.ui_add_card_open_sync_model_index();
}

pub(super) fn refresh_with(state: &mut AppState, select_first: bool) {
    state.ui_add_card_open_refresh_with(select_first);
}

pub fn load_note(state: &mut AppState, card_id: Id, note_id: Id) -> bool {
    state.ui_add_card_open_load_note(card_id, note_id)
}

pub(super) fn discard(state: &mut AppState) {
    state.ui_add_card_open_discard();
}

pub fn reset_draft(state: &mut AppState) {
    discard(state);
    focus_first_field(state);
}

impl AppState {
    fn ui_add_card_open_begin_session(&mut self) {
        if self.add.session_active {
            return;
        }
        match self.store.begin_session() {
            Ok(()) => self.add.session_active = true,
            Err(error) => self.toast(
                ToastKind::Error,
                format!("Could not start card session: {error}"),
            ),
        }
    }

    pub(super) fn ui_add_card_open_discard(&mut self) {
        self.add.edit = None;
        self.add.edit_return = None;
        self.add.deck_combo.close();
        self.add.color_picker = None;
        self.add.link_picker = None;
        self.add.tag_chips.clear();
        self.add.tags.replace_text(String::new());
        self.add.occlusion.clear();
        self.add.errors.clear();
        self.add.loaded_fields.clear();
        self.add.loaded_syntax = None;
        self.add.preview = None;
        self.add.tag_suggestions_dismissed = false;
        self.add.tag_suggestion = 0;
        for field in &mut self.add.fields {
            field.replace_text(String::new());
        }
        reset_fields(self);
        end_session(self);
    }

    pub fn ui_add_card_open_end_session(&mut self) {
        if !self.add.session_active {
            return;
        }
        self.add.session_active = false;
        self.store.end_session();
    }

    fn ui_add_card_open_focus_first_field(&mut self) {
        let fields = &mut self.add.fields;
        for field in fields.iter_mut() {
            field.focused = false;
        }
        let first = if self
            .models
            .get(self.add.model_index)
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

    pub(super) fn ui_add_card_open_list_stock_models(&mut self) {
        let missing: Vec<NoteModel> = StockModelKind::ALL
            .into_iter()
            .filter(|kind| {
                !self
                    .models
                    .iter()
                    .any(|model| StockModelKind::of(model) == Some(*kind))
            })
            .map(StockModelKind::definition)
            .collect();
        self.models.extend(missing);
    }

    fn ui_add_card_open_load_known_tags(&mut self) {
        if let Ok(tags) = self.store.tags() {
            self.add.known_tags = tags;
        }
    }

    pub fn ui_add_card_open_load_note(
        &mut self,
        card_id: Id,
        note_id: Id,
    ) -> bool {
        let Ok(Some(card)) = self.store.card(card_id) else {
            self.toast(ToastKind::Error, "Could not load card");
            return false;
        };
        let Ok(Some(note)) = self.store.note(note_id) else {
            self.toast(ToastKind::Error, "Could not load note");
            return false;
        };
        list_stock_models(self);
        let Some(index) = self
            .models
            .iter()
            .position(|model| model.id == note.model_id)
        else {
            self.toast(
                ToastKind::Error,
                "This note type is not in the collection",
            );
            return false;
        };
        discard(self);
        begin_session(self);
        load_known_tags(self);
        self.add.edit = Some((card_id, note_id));
        self.add.model_index = index;
        self.add.model_id = Some(note.model_id);
        self.add.deck_id = Some(card.deck_id);
        self.add.tag_chips.clone_from(&note.tags);
        self.add.tags.replace_text(String::new());
        let origin = if self.view == View::Review {
            View::Review
        } else {
            View::Browse
        };
        self.add.edit_return = Some(origin);
        self.previous_view = origin;
        self.sound.stop();
        self.view = View::AddCard;
        reset_fields(self);
        self.add.loaded_syntax = Some(self.options.math_syntax);
        self.add.loaded_fields =
            ranki_math::to_editor(self.options.math_syntax, &note.fields);
        for (field, loaded) in self
            .add
            .fields
            .iter_mut()
            .zip(self.add.loaded_fields.iter())
        {
            field.replace_text(loaded.editor.clone());
            field.set_caret(field.text.len());
        }
        if self
            .models
            .get(index)
            .is_some_and(NoteModel::is_image_occlusion)
        {
            super::occlusion::load(self, &note.fields);
        }
        update_preview(self);
        focus_first_field(self);
        true
    }

    pub fn ui_add_card_open_refresh(&mut self) {
        begin_session(self);
        refresh_with(self, true);
    }

    pub(super) fn ui_add_card_open_refresh_with(&mut self, select_first: bool) {
        list_stock_models(self);
        if select_first {
            sync_model_index(self);
        }
        if self.add.deck_id.is_none_or(|deck_id| {
            !self.decks.iter().any(|deck| deck.id == deck_id)
        }) {
            let selected = self
                .selected
                .filter(|id| self.decks.iter().any(|deck| deck.id == *id));
            self.add.deck_id = self
                .options
                .ui_state
                .add_card_deck
                .filter(|id| self.decks.iter().any(|deck| deck.id == *id))
                .or(selected)
                .or_else(|| self.decks.first().map(|deck| deck.id));
        }
        load_known_tags(self);
        reset_fields(self);
        update_preview(self);
    }

    pub fn ui_add_card_open_sync_model_index(&mut self) {
        let tabs = note_tabs(&self.models);
        if let Some(id) = self.add.model_id
            && let Some((_, index)) = tabs.iter().find(|(_, index)| {
                self.models.get(*index).is_some_and(|model| model.id == id)
            })
        {
            self.add.model_index = *index;
            return;
        }
        // An edit keeps the field texts it loaded, which belong to the model
        // they came from, so a miss leaves the index where it is instead of
        // falling back to another model.
        if self.add.edit.is_some() {
            return;
        }
        if self.add.model_id.is_some() {
            self.adopt_existing_model(&tabs);
            return;
        }
        if tabs.iter().any(|(_, index)| *index == self.add.model_index) {
            self.add.model_id =
                self.models.get(self.add.model_index).map(|model| model.id);
        } else if let Some((_, index)) = tabs.first() {
            self.add.model_index = *index;
            self.add.model_id = self.models.get(*index).map(|model| model.id);
        }
    }
    fn adopt_existing_model(&mut self, tabs: &[(String, usize)]) {
        let adopted = self
            .models
            .get(self.add.model_index)
            .and_then(StockModelKind::of)
            .and_then(|kind| stock_tab_index(&self.models, tabs, kind));
        if let Some(index) = adopted {
            self.add.model_index = index;
            self.add.model_id = self.models.get(index).map(|model| model.id);
            return;
        }
        if let Some((_, index)) = tabs.first() {
            self.add.model_index = *index;
            self.add.model_id = self.models.get(*index).map(|model| model.id);
            self.add.fields.clear();
        }
    }
}
