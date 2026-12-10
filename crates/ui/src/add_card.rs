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
mod scenes;
mod style;
mod tags;

use std::collections::BTreeMap;

#[cfg(test)]
use ranki_model::occlusion::OcclusionMask;

use ranki_model::Id;
use rune::TextEdit;

use crate::{app::View, card_view::Rendered};

use self::color::ColorTarget;
use self::occlusion::Occlusion;

pub use self::actions::handle;
pub use self::open::{edit_note, end_session, refresh, sync_model_index};
pub use self::scenes::{
    seed_cloze_scene, seed_edit_occlusion_scene, seed_long_edit_scene,
    seed_occlusion_scene, seed_typst_error_scene, seed_typst_scene,
};

/// State owned by the add/edit card form.
#[expect(
    clippy::struct_excessive_bools,
    reason = "form flags mirror the old add state"
)]
#[derive(Default)]
pub struct State {
    pub deck_id: Option<Id>,
    pub model_index: usize,
    /// The model `model_index` was resolved from. A reload replaces the
    /// model list wholesale, so the index alone can come to name a
    /// different note type after a deletion or reorder.
    pub model_id: Option<Id>,
    pub(crate) fields: Vec<TextEdit>,
    /// The syntax this draft's text is written in, when it came from storage.
    loaded_syntax: Option<ranki_model::MathSyntax>,
    loaded_fields: Vec<ranki_math::LoadedField>,
    fallback_field: TextEdit,
    pub(crate) tags: TextEdit,
    pub(crate) tag_chips: Vec<String>,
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
    /// Drops the deck, color, and link pickers.
    ///
    /// Navigation clears these so a picker cannot draw over the next
    /// screen.
    pub const fn clear_transient(&mut self) {
        self.deck_picker = false;
        self.color_picker = None;
        self.link_picker = None;
    }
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
        Self::default()
    }

    /// Picture the occlusion editor holds, when it holds one.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn occlusion_image(&self) -> Option<&str> {
        self.occlusion.image.as_deref()
    }

    /// Masks the occlusion editor holds.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn occlusion_masks(&self) -> &[OcclusionMask] {
        &self.occlusion.masks
    }
}
