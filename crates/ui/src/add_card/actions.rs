//! Form mutations, validation, and store writes.
use std::{collections::BTreeMap, mem::take, slice};

use ranki_model::{
    Card, CardQueue, CardType, Deck, NewNote, Note, NoteModel, StockModelKind,
    cloze_ordinals, occlusion::image_occlusion_fields,
};
use rune::{El, Key, KeyEvent, TextEdit, Tx, text};

use crate::{
    app::{State as AppState, ToastKind, UiAction, View},
    browse,
    card_view::{self, Side},
    theme::{self, TEXT_CAPTION},
};

use super::{
    ColorTarget, Occlusion, Preview, end_session, handle, refresh_with,
    widgets::wrap_markup,
};

const TAG_LIMIT: usize = 6;
/// Shortcuts that work even while a text field has focus.
#[expect(
    clippy::excessive_nesting,
    reason = "shortcut branches mirror the old key contexts"
)]
pub(super) fn add_shortcuts(
    state: &mut AppState,
    event: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if state.view != View::AddCard
        || state.confirmation.is_some()
        || state.help_open
    {
        return false;
    }
    if event.is_command('m') {
        if state
            .models
            .get(state.add.model_index)
            .is_some_and(NoteModel::is_image_occlusion)
        {
            if event.mods.shift {
                let index = state.add.occlusion.masks.len().saturating_sub(1);
                state.add.occlusion.remove_mask(index);
                state.add.errors.remove("masks");
            } else {
                state.add.occlusion.add_mask();
                state.add.errors.remove("masks");
            }
            tx.instant();
            return true;
        }
        return false;
    }
    if event.is_command('c') && event.mods.shift {
        let model = state.models.get(state.add.model_index);
        let cloze = model.is_some_and(NoteModel::is_cloze)
            && !model.is_some_and(NoteModel::is_image_occlusion);
        if cloze {
            let index = state
                .add
                .fields
                .iter()
                .position(|field| field.focused)
                .unwrap_or(0);
            wrap_markup(state, index, "{{c1::", "}}");
            tx.instant();
            return true;
        }
        return false;
    }
    if matches!(event.key, Key::Enter)
        && event.mods.cmd
        && state.add.color_picker.is_none()
    {
        handle(state, UiAction::SaveNote, tx);
        return true;
    }
    if matches!(event.key, Key::Escape) {
        if state.add.deck_picker {
            state.add.deck_picker = false;
        } else if state.add.color_picker.is_some() {
            state.add.color_picker = None;
        } else {
            handle(state, UiAction::CancelAdd, tx);
        }
        return true;
    }
    false
}

/// Moves completed words out of the tag field and into chips.
pub(super) fn sync_tags(state: &mut AppState) {
    let words: Vec<String> = state
        .add
        .tags
        .text
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let pending = !state.add.tags.text.ends_with(char::is_whitespace);
    let (complete, remainder) = if pending {
        words
            .split_last()
            .map_or((&[][..], String::new()), |(last, rest)| {
                (rest, last.clone())
            })
    } else {
        (&words[..], String::new())
    };
    for tag in complete {
        if !state.add.tag_chips.iter().any(|known| known == tag) {
            state.add.tag_chips.push(tag.clone());
        }
    }
    state.add.tags.replace_text(remainder);
    state.add.tag_suggestion = 0;
    state.add.tag_suggestions_dismissed = false;
}

pub(super) fn tag_suggestions(state: &AppState) -> Vec<String> {
    let query = state.add.tags.text.trim().to_lowercase();
    if query.is_empty() || state.add.tag_suggestions_dismissed {
        return Vec::new();
    }
    state
        .add
        .known_tags
        .iter()
        .filter(|tag| !state.add.tag_chips.iter().any(|chip| chip == *tag))
        .filter(|tag| tag.to_lowercase().contains(&query))
        .take(TAG_LIMIT)
        .cloned()
        .collect()
}

pub(super) fn choose_tag(state: &mut AppState, index: usize) {
    if let Some(tag) = tag_suggestions(state).get(index).cloned() {
        if !state.add.tag_chips.contains(&tag) {
            state.add.tag_chips.push(tag);
        }
        state.add.tags.replace_text(String::new());
        state.add.tag_suggestion = 0;
        state.add.tag_suggestions_dismissed = true;
    }
}

#[expect(clippy::wildcard_enum_match_arm, reason = "Key is non_exhaustive")]
pub(super) fn tag_key(state: &mut AppState, event: &KeyEvent) -> bool {
    let count = tag_suggestions(state).len();
    match event.key {
        Key::Down if count > 0 => {
            state.add.tag_suggestions_dismissed = false;
            state.add.tag_suggestion = state
                .add
                .tag_suggestion
                .saturating_add(1)
                .min(count.saturating_sub(1));
            true
        }
        Key::Up if count > 0 => {
            state.add.tag_suggestions_dismissed = false;
            state.add.tag_suggestion =
                state.add.tag_suggestion.saturating_sub(1);
            true
        }
        Key::Enter => {
            let index = state.add.tag_suggestion.min(count.saturating_sub(1));
            choose_tag(state, index);
            count > 0
        }
        Key::Escape => {
            state.add.tag_suggestions_dismissed = true;
            true
        }
        _ => false,
    }
}

/// Switches note type, installing a stock model when it is not yet in the collection.
pub(super) fn select_model(state: &mut AppState, index: usize) {
    if state.add.edit.is_some() {
        return;
    }
    let Some(model) = state.models.get(index).cloned() else {
        return;
    };
    state.add.model_index = index;
    state.add.errors.clear();
    if model.id > 0 {
        reset_fields(state);
        update_preview(state);
        return;
    }
    let Some(kind) = StockModelKind::of(&model) else {
        return;
    };
    match state
        .store
        .ensure_model(kind)
        .map_err(|error| error.to_string())
    {
        Ok(installed) => {
            state.reload_collection();
            if let Some(found) = state.models.iter().position(|item| {
                item.name == installed.name
                    && StockModelKind::of(item) == Some(kind)
            }) {
                state.add.model_index = found;
            }
            refresh_with(state, false);
        }
        Err(error) => {
            state.add.errors.insert(
                "model".to_owned(),
                format!("Could not install {}: {error}", model.name),
            );
        }
    }
}

pub(super) fn select_deck(state: &mut AppState, index: usize) {
    if let Some(deck) = state.decks.get(index) {
        state.add.deck_id = Some(deck.id);
        state.add.deck_picker = false;
        state.add.errors.remove("deck");
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "color, field, and value belong together"
)]
pub(super) fn apply_color(
    state: &mut AppState,
    index: usize,
    target: ColorTarget,
    value: &str,
) {
    let trimmed = value.trim();
    let value = if trimmed.starts_with('#')
        || theme::parse_hex_color(trimmed).is_none()
    {
        trimmed.to_owned()
    } else {
        format!("#{trimmed}")
    };
    let open = format!("<span style=\"{}: {value}\">", target.property());
    wrap_markup(state, index, &open, "</span>");
    state.add.color_picker = None;
}

/// Rebuilds the field editors when the note type changes.
pub(super) fn reset_fields(state: &mut AppState) {
    let names = state
        .models
        .get(state.add.model_index)
        .map(|model| model.fields.clone())
        .unwrap_or_default();
    let previous = take(&mut state.add.fields);
    state.add.fields = names
        .into_iter()
        .enumerate()
        .map(|(index, _)| {
            let mut field = TextEdit::default();
            if let Some(old) = previous.get(index) {
                field.replace_text(old.text.clone());
                field.set_caret(field.text.len());
            }
            field
        })
        .collect();
}

/// Reparses the draft into card bodies for the preview rail.
pub(super) fn update_preview(state: &mut AppState) {
    let fields: Vec<String> = state
        .add
        .fields
        .iter()
        .map(|field| field.text.clone())
        .collect();
    let syntax = state.add.draft_syntax(state.options.math_syntax);
    let stored_fields =
        match ranki_math::to_storage(syntax, &fields, &state.add.loaded_fields)
        {
            Ok(converted) => converted,
            Err(errors) => {
                state.add.preview = None;
                state.add.errors.retain(|key, _| !key.starts_with("math:"));
                for error in errors {
                    state
                        .add
                        .errors
                        .insert(format!("math:{}", error.field), error.message);
                }
                return;
            }
        };
    state.add.errors.retain(|key, _| !key.starts_with("math:"));
    if stored_fields.iter().all(|value| value.trim().is_empty()) {
        state.add.preview = None;
        return;
    }
    let Some(model) = state.models.get(state.add.model_index).cloned() else {
        state.add.preview = None;
        return;
    };
    state.add.revision = state.add.revision.wrapping_add(1);
    let id = i64::try_from(state.add.revision % 1_000_000).unwrap_or_default();
    let note = Note {
        id,
        guid: String::new(),
        model_id: model.id,
        modified: 0,
        usn: 0,
        tags: state.add.tag_chips.clone(),
        fields: stored_fields.clone(),
        sort_field: stored_fields.first().cloned().unwrap_or_default(),
        checksum: 0,
        flags: 0,
        data: String::new(),
    };
    let card = Card {
        id: 0,
        note_id: id,
        deck_id: state.add.deck_id.unwrap_or_default(),
        ordinal: 0,
        modified: 0,
        usn: 0,
        card_type: CardType::New,
        queue: CardQueue::New,
        due: 0,
        interval: 0,
        factor: 0,
        reps: 0,
        lapses: 0,
        left: 0,
        original_due: 0,
        original_deck_id: 0,
        flags: 0,
        data: String::new(),
    };
    let question =
        card_view::render_preview(&model, &note, card.ordinal, Side::Question);
    let answer =
        card_view::render_preview(&model, &note, card.ordinal, Side::Answer);
    state.add.preview = Some(Preview { question, answer });
}

/// Clears the form and its edit target.
pub(super) fn discard(state: &mut AppState) {
    state.add.edit = None;
    state.add.deck_picker = false;
    state.add.color_picker = None;
    state.add.tag_chips.clear();
    state.add.tags.replace_text(String::new());
    state.add.occlusion.clear();
    state.add.errors.clear();
    state.add.loaded_fields.clear();
    state.add.loaded_syntax = None;
    state.add.preview = None;
    state.add.tag_suggestions_dismissed = false;
    state.add.tag_suggestion = 0;
    reset_fields(state);
    end_session(state);
}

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
                browse::refresh(state);
                discard(state);
                state.view = View::Browse;
                state.persist_ui();
                tx.instant();
                state.toast(ToastKind::Success, "Card updated");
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
                discard(state);
                state.toast(
                    ToastKind::Success,
                    format!(
                        "Added {count} {}",
                        if count == 1 { "card" } else { "cards" }
                    ),
                );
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

fn draft_fields(state: &AppState, model: &NoteModel) -> Vec<String> {
    if model.is_image_occlusion() {
        let field = |index: usize| {
            state
                .add
                .fields
                .get(index)
                .map_or_else(String::new, |field| field.text.clone())
        };
        let mut fields = image_occlusion_fields(
            &field(2),
            &field(3),
            &field(4),
            state.add.occlusion.image.as_deref().unwrap_or_default(),
            &state.add.occlusion.masks,
        );
        if state.add.occlusion.mode.hides_inactive()
            && let Some(occlusion) = fields.first_mut()
        {
            *occlusion = occlusion.replace("}}", ":oi=1}}");
        }
        fields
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
        if occlusion.masks.is_empty() {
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
        .font(TEXT_CAPTION)
        .color(colors.red)
        .wrap_anywhere()
        .w_full()
}
