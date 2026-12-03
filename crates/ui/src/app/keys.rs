//! Keyboard shortcuts: the key a screen owns, and the action it raises.

use ranki_model::Rating;
use rune::{Key, KeyEvent, Tx};

use super::answer_keys::{answer_key_matches, single_char};
use super::{SetAside, State, UiAction, View, dispatch};

/// Keys the app handles once no focused control takes them.
pub fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if let Some(handled) = modal_key(state, event, tx) {
        return handled;
    }
    let Some(action) = action_for_key(state, event) else {
        return false;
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
        let closes = match &event.key {
            Key::Escape | Key::Enter => true,
            Key::Text(text) => text == "?",
            _ => false,
        };
        if closes {
            state.help_open = false;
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

/// Maps a key to the action it triggers, if any.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "keys without a shortcut are deliberately ignored"
)]
fn action_for_key(state: &State, event: &KeyEvent) -> Option<UiAction> {
    if state.view == View::AddCard && matches!(event.key, Key::Escape) {
        return Some(UiAction::CancelAdd);
    }
    if state.view == View::AddCard
        && matches!(event.key, Key::Enter)
        && (event.mods.cmd || event.mods.ctrl)
    {
        return Some(UiAction::SaveNote);
    }
    if state.view == View::Review
        && let Some(rating) = grade_for_key(state, event)
    {
        return Some(UiAction::Grade(rating));
    }
    if matches!(state.view, View::Review | View::Browse)
        && let Some(action) = set_aside_for_key(state, event)
    {
        return Some(action);
    }
    Some(match &event.key {
        Key::Escape => {
            if state.confirmation.is_some() || state.help_open {
                UiAction::CancelDialog
            } else if state.view == View::Review {
                UiAction::EndSession
            } else {
                return None;
            }
        }
        Key::Enter if state.confirmation.is_some() => UiAction::Confirm,
        Key::Enter if state.view == View::Review => UiAction::Reveal,
        Key::Text(text) => {
            let ch = single_char(text)?;
            match (ch, event.mods) {
                ('z', mods) if mods.cmd => UiAction::Undo,
                (' ', _) => UiAction::Space,
                ('r', _) if state.view == View::Review => UiAction::Retry,
                ('s', _) if state.view == View::Review => UiAction::StudyAgain,
                ('n', _) if state.view == View::Review => UiAction::NextDeck,
                ('e', _) if state.view == View::Review => UiAction::EditCard,
                ('d', _) if state.view != View::AddCard => UiAction::OpenDecks,
                ('n', _)
                    if !matches!(state.view, View::AddCard | View::Review) =>
                {
                    UiAction::OpenNoteTypes
                }
                ('g', _)
                    if !matches!(state.view, View::AddCard | View::Review) =>
                {
                    UiAction::OpenTags
                }
                ('b', _) if state.view != View::AddCard => UiAction::OpenBrowse,
                ('a', _) if state.view != View::AddCard => UiAction::OpenAdd,
                (',', _) => UiAction::OpenSettings,
                ('t', _) => UiAction::OpenStatistics,
                ('?', _) => UiAction::ToggleHelp,
                ('/', _) if state.view == View::Decks => {
                    UiAction::FocusDeckSearch
                }
                ('c', _) if state.view == View::Decks => UiAction::CreateDeck,
                (_, mods) if mods.ctrl && ch == 'z' => UiAction::Undo,
                _ => return None,
            }
        }
        Key::Command('z') => UiAction::Undo,
        Key::Up if state.view == View::Browse => UiAction::BrowseUp,
        Key::Down if state.view == View::Browse => UiAction::BrowseDown,
        Key::Function(1) => UiAction::ToggleHelp,
        Key::Function(5) => UiAction::Reload,
        _ => return None,
    })
}

/// Runs the mapped action and reports the key as handled.
fn dispatch_key(state: &mut State, action: UiAction, tx: &mut Tx) -> bool {
    dispatch(state, action, tx);
    true
}

/// The rating the configured answer key maps to, if this key is one.
fn grade_for_key(state: &State, event: &KeyEvent) -> Option<Rating> {
    [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy]
        .into_iter()
        .find(|rating| {
            answer_key_matches(state.options.study.answer_key(*rating), event)
        })
}

/// The suspend or bury the configured shortcut raises, if this key is one.
pub fn set_aside_for_key(state: &State, event: &KeyEvent) -> Option<UiAction> {
    let study = &state.options.study;
    if answer_key_matches(&study.suspend, event) {
        return Some(UiAction::SetAside(SetAside::Suspend));
    }
    if answer_key_matches(&study.bury, event) {
        return Some(UiAction::SetAside(SetAside::Bury));
    }
    None
}
