//! New-card form: deck and note type, fields, tags, preview, and occlusion.

mod actions;
mod color;
mod deck_picker;
mod fields;
mod link;
mod markup;
mod media;
mod note_types;
mod occlusion;
mod occlusion_view;
mod open;
mod overlay;
mod page;
mod preview;
mod save;
mod scene_image;
mod scenes;
mod style;
mod tags;

use std::collections::BTreeMap;

use ranki_model::Id;
use rune::TextEdit;

use crate::{app::View, card_view::Rendered};

use self::color::ColorTarget;
use self::occlusion::Occlusion;

pub use self::actions::handle;
pub use self::open::{edit_note, end_session, refresh};
pub use self::scenes::{
    seed_cloze_scene, seed_long_edit_scene, seed_occlusion_scene,
    seed_typst_error_scene, seed_typst_scene,
};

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
    color_anchors: Vec<[f32; 4]>,
    /// Height the color picker laid out to, so it can open above its button.
    color_popup_h: f32,
    /// Text and address of the link dialog for the field at this index.
    link_picker: Option<usize>,
    link_name: TextEdit,
    link_dest: TextEdit,
    link_anchors: Vec<[f32; 4]>,
    /// Height the link dialog laid out to, so it can open above its button.
    link_popup_h: f32,
    occlusion: Occlusion,
    preview: Option<Preview>,
    edit: Option<(Id, Id)>,
    /// The screen a save of this edit hands control back to: the study session
    /// when the edit started there.
    edit_return: Option<View>,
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
            color_anchors: Vec::new(),
            color_popup_h: 0.0,
            link_picker: None,
            link_name: TextEdit::default(),
            link_dest: TextEdit::default(),
            link_anchors: Vec::new(),
            link_popup_h: 0.0,
            occlusion: Occlusion::default(),
            preview: None,
            edit: None,
            edit_return: None,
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
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}
