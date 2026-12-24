mod actions;
mod deck_picker;
mod fields;
mod markup;
mod note_types;
mod occlusion;
mod occlusion_view;
mod open;
mod page;
mod preview;
mod save;
mod scenes;
mod style;
mod tags;

use std::collections::BTreeMap;

use ranki_model::Id;
use ranki_model::occlusion::OcclusionMask;
use rune::TextEdit;

use crate::{app::View, card_view::Rendered};

use self::markup::ColorTarget;
use self::occlusion::Occlusion;

pub use self::actions::handle;
pub use self::open::{end_session, load_note, refresh, sync_model_index};
pub use self::page::{overlays, view};

pub use self::open::reset_draft;
pub use self::scenes::{
    seed_cloze_scene, seed_edit_occlusion_scene, seed_long_edit_scene,
    seed_occlusion_scene, seed_typst_error_scene, seed_typst_scene,
};

#[derive(Default)]
pub struct State {
    pub deck_id: Option<Id>,
    pub model_index: usize,
    pub model_id: Option<Id>,
    pub fields: Vec<TextEdit>,
    loaded_syntax: Option<ranki_model::MathSyntax>,
    loaded_fields: Vec<ranki_math::LoadedField>,
    fallback_field: TextEdit,
    pub tags: TextEdit,
    pub tag_chips: Vec<String>,
    known_tags: Vec<String>,
    tag_suggestion: usize,
    tag_suggestions_dismissed: bool,
    tag_anchor: [f32; 4],
    pub errors: BTreeMap<String, String>,
    pub deck_combo: rune_kit::ComboboxState,
    color_hex: TextEdit,
    color_picker: Option<(ColorTarget, usize)>,
    color_anchors: Vec<[f32; 4]>,
    color_popup_h: f32,
    link_picker: Option<usize>,
    link_name: TextEdit,
    link_dest: TextEdit,
    link_anchors: Vec<[f32; 4]>,
    link_popup_h: f32,
    occlusion: Occlusion,
    preview: Option<Preview>,
    edit: Option<(Id, Id)>,
    edit_return: Option<View>,
    session_active: bool,
    revision: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub question: Rendered,
    pub answer: Rendered,
}

#[derive(Clone, PartialEq)]
pub struct SavedDraft {
    fields: Vec<String>,
    tags: String,
    chips: Vec<String>,
    deck_id: Option<Id>,
    model_id: Option<Id>,
    edit: Option<(Id, Id)>,
    image: Option<String>,
    masks: Vec<OcclusionMask>,
}
impl State {
    pub fn clear_transient(&mut self) {
        self.deck_combo.close();
        self.color_picker = None;
        self.link_picker = None;
    }

    #[must_use]
    pub const fn editing_note(&self) -> Option<Id> {
        match self.edit {
            Some((_, note_id)) => Some(note_id),
            None => None,
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> SavedDraft {
        SavedDraft {
            fields: self
                .fields
                .iter()
                .map(|field| field.text.clone())
                .collect(),
            tags: self.tags.text.clone(),
            chips: self.tag_chips.clone(),
            deck_id: self.deck_id,
            model_id: self.model_id,
            edit: self.edit,
            image: self.occlusion.image.clone(),
            masks: self.occlusion.masks.clone(),
        }
    }

    #[must_use]
    pub fn matches_snapshot(&self, snapshot: &SavedDraft) -> bool {
        *snapshot == self.snapshot()
    }
    #[must_use]
    pub fn draft_syntax(
        &self,
        configured: ranki_model::MathSyntax,
    ) -> ranki_model::MathSyntax {
        self.loaded_syntax.unwrap_or(configured)
    }

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl State {
    pub fn insert_field(&mut self, index: usize, text: &str) {
        let field = self
            .fields
            .get_mut(index)
            .unwrap_or(&mut self.fallback_field);
        field.insert(text);
    }
}
