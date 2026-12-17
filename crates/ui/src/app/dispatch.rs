use rune::Tx;

use super::{State, ToastKind, UiAction, View};
use crate::{add_card, browse, decks, nav, review, statistics, sync};

pub fn dispatch(state: &mut State, action: &UiAction, tx: &mut Tx) {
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
        UiAction::SetTheme(choice) => apply_theme(state, *choice, tx),
        UiAction::SetAmoled(amoled) => {
            apply_amoled(state, *amoled, tx);
        }
        UiAction::SetReduceMotion(motion) => {
            state.options.reduce_motion = *motion;
            state.save_toast("");
        }
        UiAction::SetMathSyntax(syntax) => {
            state.options.math_syntax = *syntax;
            save_math_syntax(state);
        }
        UiAction::ToggleHelp => toggle_help(state),
        UiAction::Confirm => nav::confirm(state, tx),
        UiAction::CancelDialog => {
            state.confirmation = None;
            nav::close_help(state);
        }
    }
}

fn apply_theme(state: &mut State, choice: crate::ThemeChoice, tx: &mut Tx) {
    state.options.theme = choice;
    state.land_theme_change(tx);
    state.save_toast("");
}

fn apply_amoled(state: &mut State, amoled: bool, tx: &mut Tx) {
    state.options.amoled = amoled;
    state.land_theme_change(tx);
    state.save_toast("");
}

fn save_math_syntax(state: &mut State) {
    if let Err(error) = (state.save_settings)(&state.options) {
        state.toast(ToastKind::Error, error);
    }
}

fn toggle_help(state: &mut State) {
    if state.help_open() {
        nav::close_help(state);
    } else {
        state.set_help_open(true);
    }
}

fn focus_search(state: &State, tx: &mut Tx) {
    let key = match state.view {
        View::Decks => "decks-search",
        View::Browse => "browse-search",
        View::Tags => "tags-search",
        View::Review
        | View::AddCard
        | View::Settings
        | View::Statistics
        | View::NoteTypes => return,
    };
    tx.focus(key, true);
}
