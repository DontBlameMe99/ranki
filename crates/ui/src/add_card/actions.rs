use ranki_model::NoteModel;
use rune::{Key, KeyEvent, Tx};

use crate::app::{Action, State as AppState, UiAction, View, keymap};

use super::markup::wrap_markup;
use super::open::discard;
use super::save::save_note;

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
                let last = state.add.occlusion.masks.len().saturating_sub(1);
                let index = state.add.occlusion.selected.unwrap_or(last);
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
    let modified = event.mods.cmd || event.mods.ctrl || event.mods.alt;
    if modified
        && state.add.color_picker.is_none()
        && keymap::matches(
            keymap::key(&state.options.shortcuts, Action::SaveNote),
            event,
        )
    {
        handle(state, UiAction::SaveNote, tx);
        return true;
    }
    if matches!(event.key, Key::Escape) {
        if state.add.deck_combo.is_open() {
            state.add.deck_combo.close();
        } else if state.add.color_picker.is_some() {
            state.add.color_picker = None;
        } else if state.add.link_picker.is_some() {
            state.add.link_picker = None;
        } else {
            handle(state, UiAction::CancelAdd, tx);
        }
        return true;
    }
    false
}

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
            state.sound.stop();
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
