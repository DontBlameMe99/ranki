//! Saving the draft: validation, duplicate handling, and the store write.

use std::{collections::BTreeMap, slice};

use ranki_model::{
    Deck, NewNote, NoteModel, cloze_ordinals, occlusion::image_occlusion_fields,
};
use rune::{El, Transition, Tx, text};

use crate::{
    app::{State as AppState, ToastKind, View},
    browse, review,
    theme::{self, TEXT_CAPTION},
};

use super::occlusion::Occlusion;
use super::open::reset_draft;

/// Validates and writes the draft to the store.
#[expect(
    clippy::too_many_lines,
    clippy::excessive_nesting,
    reason = "one write and its validation"
)]
pub(super) fn save_note(state: &mut AppState, tx: &mut Tx) {
    if state.view != View::AddCard {
        return;
    }
    let Some(deck) = state
        .add
        .deck_id
        .and_then(|id| state.decks.iter().find(|deck| deck.id == id).cloned())
    else {
        state
            .add
            .errors
            .insert("deck".to_owned(), "Choose a deck first".to_owned());
        return;
    };
    let Some(model) = state.models.get(state.add.model_index).cloned() else {
        state
            .add
            .errors
            .insert("model".to_owned(), "Choose a note type first".to_owned());
        return;
    };
    let fields = draft_fields(state, &model);
    let mut tags = state.add.tag_chips.clone();
    for tag in state.add.tags.text.split_whitespace() {
        if !tags.iter().any(|known| known == tag) {
            tags.push(tag.to_owned());
        }
    }
    state.add.errors = validate(&deck, &model, &fields, &state.add.occlusion);
    if let Some(message) = notice_from(&state.add.errors) {
        state.toast(ToastKind::Error, message);
    }
    if !state.add.errors.is_empty() {
        return;
    }
    let syntax = state.add.draft_syntax(state.options.math_syntax);
    let stored_fields =
        match ranki_math::to_storage(syntax, &fields, &state.add.loaded_fields)
        {
            Ok(converted) => converted,
            Err(errors) => {
                for error in errors {
                    state
                        .add
                        .errors
                        .insert(format!("math:{}", error.field), error.message);
                }
                return;
            }
        };
    let edit = state.add.edit;
    let return_to = state.add.edit_return;
    if let Some((_, note_id)) = edit {
        let Ok(Some(mut saved)) = state.store.note(note_id) else {
            state.toast(ToastKind::Error, "That card no longer exists");
            return;
        };
        saved.model_id = model.id;
        saved.fields = stored_fields;
        saved.tags = tags;
        match state.store.update_note(&saved, deck.id) {
            Ok(()) => {
                state.add.edit = None;
                state.reload_collection();
                state.record_local_write();
                reset_draft(state);
                state.toast(ToastKind::Success, "Card updated");
                if return_to == Some(View::Review) {
                    review::resume(state, note_id, tx);
                } else {
                    browse::refresh(state);
                    state.sound.stop();
                    state.view = View::Browse;
                    state.persist_ui();
                    tx.instant();
                }
            }
            Err(error) => {
                state.toast(
                    ToastKind::Error,
                    format!("Could not update card: {error}"),
                );
            }
        }
    } else {
        let note = NewNote {
            model_id: model.id,
            deck_id: deck.id,
            fields: stored_fields,
            tags,
        };
        match state.store.add_note(&note) {
            Ok(ids) => {
                let count = ids.len();
                state.reload_collection();
                state.record_local_write();
                reset_draft(state);
                state.toast(
                    ToastKind::Success,
                    format!(
                        "Added {count} {}",
                        if count == 1 { "card" } else { "cards" }
                    ),
                );
                tx.instant();
            }
            Err(error) => {
                let duplicate = matches!(&error, ranki_model::StoreError::InvalidData(message)
                    if message.eq_ignore_ascii_case("duplicate"));
                if duplicate {
                    state.add.errors.insert(
                        "field:0".to_owned(),
                        "A note with this first field already exists"
                            .to_owned(),
                    );
                } else {
                    state.toast(
                        ToastKind::Error,
                        format!("Could not add note: {error}"),
                    );
                }
            }
        }
    }
}

/// The occlusion editor's draft-level message. It keeps its place in the
/// errors so the save still waits for it, but it becomes a toast instead of a
/// line under a field.
fn notice_from(errors: &BTreeMap<String, String>) -> Option<String> {
    errors
        .get("occlusion")
        .or_else(|| errors.get("masks"))
        .cloned()
}

fn draft_fields(state: &AppState, model: &NoteModel) -> Vec<String> {
    if model.is_image_occlusion() {
        let field = |index: usize| {
            state
                .add
                .fields
                .get(index)
                .map_or_else(String::new, |field| field.text.clone())
        };
        image_occlusion_fields(
            &field(2),
            &field(3),
            &field(4),
            state.add.occlusion.image.as_deref().unwrap_or_default(),
            &state.add.occlusion.masks,
            state.add.occlusion.mode.hides_all(),
        )
    } else {
        state
            .add
            .fields
            .iter()
            .map(|field| field.text.clone())
            .collect()
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "one validation pass over the draft"
)]
fn validate(
    deck: &Deck,
    model: &NoteModel,
    fields: &[String],
    occlusion: &Occlusion,
) -> BTreeMap<String, String> {
    let mut errors = BTreeMap::new();
    if deck.name.trim().is_empty() || deck.id <= 0 {
        let _ =
            errors.insert("deck".to_owned(), "Choose a deck first".to_owned());
    }
    if model.id <= 0 {
        let _ = errors.insert(
            "model".to_owned(),
            "This note type is not in the collection".to_owned(),
        );
    }
    if model.is_image_occlusion() {
        if occlusion.image.as_deref().is_none_or(str::is_empty) {
            let _ = errors.insert(
                "occlusion".to_owned(),
                "Upload an image first".to_owned(),
            );
        }
        if occlusion.masks.iter().all(|mask| mask.shape.is_label()) {
            let _ = errors.insert(
                "masks".to_owned(),
                "Draw at least one mask on the image".to_owned(),
            );
        }
        return errors;
    }
    if fields.is_empty() || fields.iter().all(|value| value.trim().is_empty()) {
        let _ = errors.insert(
            "field:0".to_owned(),
            "Enter text in at least one field".to_owned(),
        );
    }
    if model.is_cloze()
        && fields.iter().any(|value| !value.trim().is_empty())
        && !fields.iter().any(|value| {
            cloze_ordinals(slice::from_ref(value))
                .iter()
                .any(|ordinal| *ordinal < 500)
        })
    {
        let _ = errors.insert(
            "fields".to_owned(),
            "Cloze notes need a {{c1::answer}} marker".to_owned(),
        );
    }
    if model.card_ordinals(fields).is_empty() {
        let _ = errors.insert(
            "fields".to_owned(),
            "This note type would not create any cards".to_owned(),
        );
    }
    errors
}

pub(super) fn validation(message: &str, colors: theme::Palette) -> El {
    text(message.to_owned())
        .key(format!("validation:{message}"))
        .font(TEXT_CAPTION)
        .color(colors.red)
        .wrap_anywhere()
        .w_full()
        .transition(Transition::none())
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{notice_from, validate};
    use crate::add_card::occlusion::Occlusion;
    use ranki_model::occlusion::{MaskShape, OcclusionMask, label_rect};
    use ranki_model::{Deck, StockModelKind};

    #[test]
    fn an_empty_occlusion_editor_reports_why_the_save_stopped() {
        let mut errors = BTreeMap::new();
        errors.insert(
            "masks".to_owned(),
            "Draw at least one mask on the image".to_owned(),
        );
        assert_eq!(
            notice_from(&errors).as_deref(),
            Some("Draw at least one mask on the image")
        );
        errors
            .insert("occlusion".to_owned(), "Upload an image first".to_owned());
        assert_eq!(
            notice_from(&errors).as_deref(),
            Some("Upload an image first"),
            "the missing picture comes first"
        );
        assert_eq!(notice_from(&BTreeMap::new()), None);
    }

    #[test]
    fn a_note_that_only_holds_labels_still_asks_for_a_mask() {
        let deck = Deck {
            id: 1,
            name: "Deck".to_owned(),
            description: String::new(),
        };
        let model = StockModelKind::ImageOcclusion.definition();
        let occlusion = Occlusion {
            image: Some("diagram.png".to_owned()),
            masks: vec![OcclusionMask {
                shape: MaskShape::Text,
                rect: label_rect((0.1, 0.1), "Title", 0.05),
                text: "Title".to_owned(),
                font_size: 0.05,
                ..OcclusionMask::default()
            }],
            ..Occlusion::default()
        };
        let errors = validate(&deck, &model, &[], &occlusion);
        assert!(
            errors.contains_key("masks"),
            "a label makes no card, so the note needs a mask"
        );
    }
}
