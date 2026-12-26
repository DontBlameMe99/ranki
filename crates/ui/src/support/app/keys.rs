use rune::{Key, KeyEvent, Tx};

use super::{State, UiAction, View, dispatch, keymap, keymap::Action};
use crate::{
    browse, components, deck_options, decks, exam, nav::close_help, note_types,
    tags,
};
pub fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if state.sync.conflict.is_some() {
        return true;
    }
    if state.help_open() && keymap::capture(state, event) {
        return true;
    }
    if let Some(handled) = modal_key(state, event, tx) {
        return handled;
    }
    if event.is_command('a') && !event.mods.shift && !event.mods.alt {
        let selected = match state.view {
            View::Browse => browse::select_all(state),
            View::Tags => tags::select_all(state),
            View::NoteTypes => note_types::select_all(state),
            View::Decks
            | View::Review
            | View::AddCard
            | View::Settings
            | View::Statistics => false,
        };
        if selected {
            return true;
        }
    }
    if state.view == View::AddCard && matches!(event.key, Key::Escape) {
        return dispatch_key(state, &UiAction::CancelAdd, tx);
    }
    let modified =
        event.mods.cmd || event.mods.ctrl || event.mods.alt || event.mods.shift;
    if state.view == View::Review
        && matches!(event.key, Key::Enter)
        && !modified
    {
        return dispatch_key(state, &UiAction::Reveal, tx);
    }
    if state.view == View::Decks
        && matches!(event.key, Key::Enter)
        && !modified
        && !decks::navigation_blocked(state)
    {
        return dispatch_key(state, &UiAction::StudySelectedDeck, tx);
    }
    if let Some(action) = keymap::action_for(state, event) {
        return dispatch_key(state, &action.ui_action(), tx);
    }
    if state.view == View::Browse
        && matches!(event.key, Key::Up | Key::Down)
        && browse::navigation_keys(state, event, tx)
    {
        return true;
    }
    if state.view == View::Decks
        && matches!(event.key, Key::Up | Key::Down | Key::Left | Key::Right)
        && decks::navigation_keys(state, event, tx)
    {
        return true;
    }
    let action = if let Key::Text(text) = &event.key {
        if text == "/"
            && matches!(state.view, View::Decks | View::Browse | View::Tags)
        {
            UiAction::FocusSearch
        } else if state.view == View::Decks && text == "c" {
            UiAction::CreateDeck
        } else {
            return false;
        }
    } else {
        return false;
    };

    dispatch_key(state, &action, tx)
}

fn modal_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> Option<bool> {
    if state.confirmation.is_some() {
        if matches!(&event.key, Key::Escape) {
            dispatch(state, &UiAction::CancelDialog, tx);
        } else if matches!(&event.key, Key::Enter) {
            dispatch(state, &UiAction::Confirm, tx);
        }

        return Some(true);
    }
    if state.nav.more_open {
        if matches!(event.key, Key::Escape) {
            state.nav.more_open = false;
        }
        return Some(true);
    }
    if state.help_open() {
        let toggle = keymap::key(&state.options.shortcuts, Action::Shortcuts);
        let closes = matches!(event.key, Key::Escape | Key::Enter)
            || keymap::matches(toggle, event);
        if closes {
            close_help(state);
        }
        return Some(true);
    }
    if state.deck_options.deck.is_some() {
        return Some(
            components::DialogKeys::new(
                deck_options::close,
                deck_options::save::save,
            )
            .handle(state, event),
        );
    }
    if state.exam.deck.is_some() {
        return Some(
            components::DialogKeys::new(exam::close, exam::save)
                .handle(state, event),
        );
    }
    if state.note_types.create.is_some() {
        return Some(false);
    }
    if state.tags.has_dialog() {
        return Some(false);
    }
    None
}

fn dispatch_key(state: &mut State, action: &UiAction, tx: &mut Tx) -> bool {
    dispatch(state, action, tx);
    true
}
