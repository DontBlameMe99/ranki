//! Keyboard shortcuts: the key a screen owns, and the action it raises.

use rune::{Key, KeyEvent, Tx};

use super::{State, UiAction, View, dispatch, keymap, keymap::Action};
use crate::{browse, decks, nav::close_help};
/// Keys the app handles once no focused control takes them.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "keys without a shortcut are deliberately ignored"
)]
pub fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    // A sync conflict owns every key until the user picks a copy.
    if state.sync.conflict.is_some() {
        return true;
    }
    if state.help_open && keymap::capture(state, event) {
        return true;
    }
    if let Some(handled) = modal_key(state, event, tx) {
        return handled;
    }
    if state.view == View::AddCard && matches!(event.key, Key::Escape) {
        return dispatch_key(state, UiAction::CancelAdd, tx);
    }
    // Bare Enter shows the answer in Review and confirms dialogs. It stays
    // fixed, so it runs before a configurable key; a modified Enter may bind.
    let modified =
        event.mods.cmd || event.mods.ctrl || event.mods.alt || event.mods.shift;
    if state.view == View::Review
        && matches!(event.key, Key::Enter)
        && !modified
    {
        return dispatch_key(state, UiAction::Reveal, tx);
    }
    // Bare Enter studies the deck the arrows selected. It stays fixed, like
    // Review's Enter, and a dialog or the search field keeps its Enter.
    if state.view == View::Decks
        && matches!(event.key, Key::Enter)
        && !modified
        && !decks::navigation_blocked(state)
    {
        return dispatch_key(state, UiAction::StudySelectedDeck, tx);
    }
    if let Some(action) = keymap::action_for(state, event) {
        return dispatch_key(state, action.ui_action(), tx);
    }
    // The Browse list walks with Up and Down even when no row or field has
    // the keyboard. A focused control inside the page owns them through the
    // page's own preview, so this only covers the focused-nothing case.
    if state.view == View::Browse
        && matches!(event.key, Key::Up | Key::Down)
        && browse::navigation_keys(state, event, tx)
    {
        return true;
    }
    // The Decks list walks the same way when nothing on the page owns the
    // arrows. The search field keeps them while it is focused.
    if state.view == View::Decks
        && matches!(event.key, Key::Up | Key::Down | Key::Left | Key::Right)
        && decks::navigation_keys(state, event, tx)
    {
        return true;
    }
    // Keys the sheet leaves out: the search shortcut every searching screen
    // shares, and the one local key the decks screen owns.
    let action = match &event.key {
        Key::Text(text)
            if text == "/"
                && matches!(
                    state.view,
                    View::Decks | View::Browse | View::Tags
                ) =>
        {
            UiAction::FocusSearch
        }
        Key::Text(text) if state.view == View::Decks && text == "c" => {
            UiAction::CreateDeck
        }
        _ => return false,
    };
    dispatch_key(state, action, tx)
}

/// Consumes the key when a dialog or a blocked screen owns it.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "keys without a shortcut are deliberately ignored"
)]
fn modal_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> Option<bool> {
    if state.confirmation.is_some() {
        match event.key {
            Key::Escape => dispatch(state, UiAction::CancelDialog, tx),
            Key::Enter => dispatch(state, UiAction::Confirm, tx),
            _ => {}
        }
        return Some(true);
    }
    if state.nav.more_open {
        if matches!(event.key, Key::Escape) {
            state.nav.more_open = false;
        }
        return Some(true);
    }
    if state.help_open {
        let toggle = keymap::key(&state.options.shortcuts, Action::Shortcuts);
        let closes = matches!(event.key, Key::Escape | Key::Enter)
            || keymap::matches(toggle, event);
        if closes {
            close_help(state);
        }
        return Some(true);
    }
    if state.deck_options.deck.is_some() {
        return Some(false);
    }
    // The new-note-type dialog and its fields own every key while it is open.
    if state.note_types.create.is_some() {
        return Some(false);
    }
    // The tag dialog and its field own every key while it is open.
    if state.tags.dialog.is_some() {
        return Some(false);
    }
    None
}

/// Runs the mapped action and reports the key as handled.
fn dispatch_key(state: &mut State, action: UiAction, tx: &mut Tx) -> bool {
    dispatch(state, action, tx);
    true
}

/// The suspend or bury the configured shortcut raises, if this key is one.
pub fn set_aside_for_key(state: &State, event: &KeyEvent) -> Option<UiAction> {
    [Action::Suspend, Action::Bury]
        .into_iter()
        .find_map(|action| {
            let sequence = keymap::key(&state.options.shortcuts, action);
            keymap::matches(sequence, event).then(|| action.ui_action())
        })
}
