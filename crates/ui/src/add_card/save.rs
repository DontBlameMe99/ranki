use std::{collections::BTreeMap, slice};

use ranki_model::{
    Deck, Id, ImageOcclusionDraft, NewNote, NoteModel, StoreError,
    cloze_ordinals,
};
use rune::{El, Transition, Tx, text};

use crate::{
    app::{State as AppState, ToastKind, View},
    browse,
    browse::{Outcome, queue_write},
    review,
    theme::{self, TEXT_CAPTION},
};

use super::SavedDraft;
use super::occlusion::Occlusion;

fn add_tag(tags: &mut Vec<String>, tag: &str) {
    if !tags.iter().any(|known| known == tag) {
        tags.push(tag.to_owned());
    }
}

struct SavedNoteFields {
    note_id: Id,
    model_id: Id,
    deck_id: Id,
    stored_fields: Vec<String>,
    tags: Vec<String>,
}

fn update_saved(
    store: &mut dyn ranki_model::Store,
    note: SavedNoteFields,
) -> Result<(), StoreError> {
    let SavedNoteFields {
        note_id,
        model_id,
        deck_id,
        stored_fields,
        tags,
    } = note;
    let mut saved = store
        .note(note_id)?
        .ok_or_else(|| StoreError::NotFound(format!("note {note_id}")))?;
    saved.model_id = model_id;
    saved.fields = stored_fields;
    saved.tags = tags;
    store.update_note(&saved, deck_id)
}

pub(super) fn save_note(state: &mut AppState, tx: &mut Tx) {
    if state.view != View::AddCard {
        return;
    }
    let Some(prepared) = PreparedSave::prepare(state) else {
        return;
    };
    prepared.commit(state, tx);
}

struct PreparedSave {
    model_id: Id,
    deck_id: Id,
    stored_fields: Vec<String>,
    tags: Vec<String>,
    snapshot: SavedDraft,
    edit: Option<(Id, Id)>,
    return_to: Option<View>,
}

impl PreparedSave {
    fn prepare(state: &mut AppState) -> Option<Self> {
        let Some(deck) = state.add.deck_id.and_then(|id| {
            state.decks.iter().find(|deck| deck.id == id).cloned()
        }) else {
            state
                .add
                .errors
                .insert("deck".to_owned(), "Choose a deck first".to_owned());
            return None;
        };
        let Some(model) = state.models.get(state.add.model_index).cloned()
        else {
            state.add.errors.insert(
                "model".to_owned(),
                "Choose a note type first".to_owned(),
            );
            return None;
        };
        let fields = draft_fields(state, &model);
        let mut tags = state.add.tag_chips.clone();
        for tag in state.add.tags.text.split_whitespace() {
            add_tag(&mut tags, tag);
        }
        state.add.errors = validate(ValidationInput {
            deck: &deck,
            model: &model,
            fields: &fields,
            occlusion: &state.add.occlusion,
        });
        if let Some(message) = notice_from(&state.add.errors) {
            state.toast(ToastKind::Error, message);
        }
        if !state.add.errors.is_empty() {
            return None;
        }
        let stored_fields = storage_fields(state, &fields)?;
        Some(Self {
            model_id: model.id,
            deck_id: deck.id,
            stored_fields,
            tags,
            snapshot: state.add.snapshot(),
            edit: state.add.edit,
            return_to: state.add.edit_return,
        })
    }

    fn commit(self, state: &mut AppState, tx: &mut Tx) {
        if self.edit.is_some() {
            self.update(state, tx);
        } else {
            self.add(state, tx);
        }
    }

    fn update(self, state: &mut AppState, tx: &mut Tx) {
        let Some((_, note_id)) = self.edit else {
            return;
        };
        let model_id = self.model_id;
        let deck_id = self.deck_id;
        let stored_fields = self.stored_fields;
        let tags = self.tags;
        let snapshot = self.snapshot;
        let return_to = self.return_to;
        queue_write(state, move |store| {
            let written = update_saved(
                store,
                SavedNoteFields {
                    note_id,
                    model_id,
                    deck_id,
                    stored_fields,
                    tags,
                },
            );
            match written {
                Ok(()) => Outcome {
                    notes: vec![note_id],
                    saved: Some(note_id),
                    saved_draft: Some(snapshot),
                    toast: Some((
                        ToastKind::Success,
                        String::from("Card updated"),
                    )),
                    ..Outcome::default()
                },
                Err(error) => Outcome {
                    saved: Some(note_id),
                    error: Some(error),
                    failed: Some("update card"),
                    ..Outcome::default()
                },
            }
        });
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

    fn add(self, state: &mut AppState, tx: &mut Tx) {
        let note = NewNote {
            model_id: self.model_id,
            deck_id: self.deck_id,
            fields: self.stored_fields,
            tags: self.tags,
        };
        let snapshot = self.snapshot;
        queue_write(state, move |store| {
            added_outcome(store.add_note(&note), snapshot)
        });
        tx.instant();
    }
}

fn storage_fields(
    state: &mut AppState,
    fields: &[String],
) -> Option<Vec<String>> {
    let syntax = state.add.draft_syntax(state.options.math_syntax);
    match ranki_math::to_storage(syntax, fields, &state.add.loaded_fields) {
        Ok(converted) => Some(converted),
        Err(errors) => {
            for error in errors {
                state
                    .add
                    .errors
                    .insert(format!("math:{}", error.field), error.message);
            }
            None
        }
    }
}

fn added_outcome(
    result: Result<Vec<Id>, StoreError>,
    snapshot: SavedDraft,
) -> Outcome {
    match result {
        Ok(ids) => {
            let count = ids.len();
            Outcome {
                saved: ids.first().copied(),
                saved_draft: Some(snapshot),
                toast: Some((
                    ToastKind::Success,
                    format!(
                        "Added {count} {}",
                        if count == 1 { "card" } else { "cards" }
                    ),
                )),
                ..Outcome::default()
            }
        }
        Err(error) => {
            let duplicate = matches!(&error, StoreError::InvalidData(message)
                if message.eq_ignore_ascii_case("duplicate"));
            if duplicate {
                Outcome::toast(
                    ToastKind::Error,
                    String::from("A note with this first field already exists"),
                )
            } else {
                Outcome::failed(error, "add note")
            }
        }
    }
}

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
        ImageOcclusionDraft {
            header: field(2),
            back_extra: field(3),
            comments: field(4),
            image: state.add.occlusion.image.clone().unwrap_or_default(),
            masks: state.add.occlusion.masks.clone(),
            hides_inactive: state.add.occlusion.hide_all,
        }
        .into_fields()
    } else {
        state
            .add
            .fields
            .iter()
            .map(|field| field.text.clone())
            .collect()
    }
}

#[derive(Clone, Copy)]
struct ValidationInput<'a> {
    deck: &'a Deck,
    model: &'a NoteModel,
    fields: &'a [String],
    occlusion: &'a Occlusion,
}

fn validate(input: ValidationInput<'_>) -> BTreeMap<String, String> {
    let ValidationInput {
        deck,
        model,
        fields,
        occlusion,
    } = input;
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
