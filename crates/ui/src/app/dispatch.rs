//! Routes one user action to the screen that owns it.

use rune::Tx;

use super::collection::confirmed_reload;
use super::{
    Confirmation, EXTERNAL_CHANGE_MESSAGE, State, ToastKind, UiAction, View,
    request_reload,
};
use crate::{add_card, browse, decks, nav, review, statistics, sync};

/// Routes one action to the screen that owns it.
#[expect(
    clippy::too_many_lines,
    reason = "one table lists every action the shell routes"
)]
pub fn dispatch(state: &mut State, action: UiAction, tx: &mut Tx) {
    if state.stale_external
        && matches!(
            &action,
            UiAction::Grade(_)
                | UiAction::SetAside(_)
                | UiAction::Undo
                | UiAction::SaveNote
                | UiAction::Space
                | UiAction::Reveal
        )
    {
        state.toast(ToastKind::Error, EXTERNAL_CHANGE_MESSAGE);
        return;
    }
    match action {
        UiAction::SetAside(_) | UiAction::Undo
            if state.view == View::Browse =>
        {
            browse::handle(state, action, tx);
        }
        UiAction::Space if state.view == View::Decks => {
            decks::handle(state, action, tx);
        }
        UiAction::Reveal
        | UiAction::Space
        | UiAction::Grade(_)
        | UiAction::SetAside(_)
        | UiAction::Retry
        | UiAction::Undo
        | UiAction::StudyAgain
        | UiAction::StudyAhead
        | UiAction::EndSession
        | UiAction::EditCard
        | UiAction::NextDeck => review::handle(state, action, tx),
        UiAction::CreateDeck => decks::handle(state, action, tx),
        UiAction::FocusSearch => focus_search(state, tx),
        UiAction::ClearBrowseSearch
        | UiAction::BrowseUp
        | UiAction::BrowseDown => {
            browse::handle(state, action, tx);
        }
        UiAction::SaveNote | UiAction::CancelAdd => {
            add_card::handle(state, action, tx);
        }
        UiAction::RetryStatistics | UiAction::SetStatsRange(_) => {
            statistics::handle(state, action, tx);
        }
        UiAction::SyncNow | UiAction::ToggleAutoSync => {
            sync::handle(state, action, tx);
        }
        UiAction::OpenDecks => state.goto(View::Decks, tx),
        UiAction::OpenBrowse => state.goto(View::Browse, tx),
        UiAction::OpenAdd => state.goto(View::AddCard, tx),
        UiAction::OpenSettings => state.goto(View::Settings, tx),
        UiAction::OpenNoteTypes => state.goto(View::NoteTypes, tx),
        UiAction::OpenTags => state.goto(View::Tags, tx),
        UiAction::OpenStatistics => {
            state.statistics.heatmap_aligned_width = 0.0;
            state.goto(View::Statistics, tx);
        }
        UiAction::SetTheme(choice) => {
            state.options.theme = choice;
            state.land_theme_change(tx);
            if let Err(error) = state.save_now() {
                state.toast(ToastKind::Error, error);
            }
        }
        UiAction::SetAmoled(amoled) => {
            state.options.amoled = amoled;
            state.land_theme_change(tx);
            if let Err(error) = state.save_now() {
                state.toast(ToastKind::Error, error);
            }
        }
        UiAction::SetReduceMotion(motion) => {
            state.options.reduce_motion = motion;
            if let Err(error) = state.save_now() {
                state.toast(ToastKind::Error, error);
            }
        }
        UiAction::SetMathSyntax(syntax) => {
            state.options.math_syntax = syntax;
            if let Err(error) = (state.save_settings)(&state.options) {
                state.toast(ToastKind::Error, error);
            }
        }
        UiAction::ToggleHelp => {
            if state.help_open {
                nav::close_help(state);
            } else {
                state.help_open = true;
            }
        }
        UiAction::Confirm => {
            if state.confirmation == Some(Confirmation::Reload) {
                confirmed_reload(state, tx);
            } else {
                nav::confirm(state, tx);
            }
        }
        UiAction::CancelDialog => {
            state.confirmation = None;
            nav::close_help(state);
        }
        UiAction::Reload => request_reload(state, tx),
    }
}

/// Moves the keyboard to the search field of the screen on top.
fn focus_search(state: &State, tx: &mut Tx) {
    let key = match state.view {
        View::Decks => "decks-search-input",
        View::Browse => "browse-search-input",
        View::Tags => "tags-search-input",
        View::Review
        | View::AddCard
        | View::Settings
        | View::Statistics
        | View::NoteTypes => return,
    };
    tx.focus(key, true);
}
