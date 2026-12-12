//! Routes one user action to the screen that owns it.

use rune::Tx;

use super::{State, ToastKind, UiAction, View};
use crate::{add_card, browse, decks, nav, review, statistics, sync};

/// Routes one action to the screen that owns it.
#[expect(
    clippy::too_many_lines,
    reason = "one table lists every action the shell routes"
)]
pub fn dispatch(state: &mut State, action: UiAction, tx: &mut Tx) {
    // A sync conflict blocks the app until the user picks a copy. The modal's
    // own buttons call the sync commands directly, so nothing needs this path.
    if state.sync.conflict.is_some() {
        return;
    }
    match action {
        UiAction::SetAside(_) | UiAction::Undo
            if state.view == View::Browse =>
        {
            browse::handle(state, action, tx);
        }
        UiAction::Space | UiAction::StudySelectedDeck
            if state.view == View::Decks =>
        {
            decks::handle(state, action, tx);
        }
        UiAction::StudySelectedDeck => {}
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
        UiAction::CreateDeck | UiAction::StartStudy => {
            decks::handle(state, action, tx);
        }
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
            state.save_toast("");
        }
        UiAction::SetAmoled(amoled) => {
            state.options.amoled = amoled;
            state.land_theme_change(tx);
            state.save_toast("");
        }
        UiAction::SetReduceMotion(motion) => {
            state.options.reduce_motion = motion;
            state.save_toast("");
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
        UiAction::Confirm => nav::confirm(state, tx),
        UiAction::CancelDialog => {
            state.confirmation = None;
            nav::close_help(state);
        }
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
