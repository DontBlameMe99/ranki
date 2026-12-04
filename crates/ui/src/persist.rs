//! One snapshot of the durable window state.
//!
//! The snapshot lives in `UiState`, which is written to `ui-state.json` in the
//! cache directory by the injected saver. [`super::app::poll`] captures it
//! after every change, so screens never need their own save calls. The
//! exhaustive destructuring below makes a new root field a compile error until
//! it is classified here.
//!
//! Settings are not part of the snapshot. Theme, motion and auto sync are
//! written to `config.toml` by the saver instead, so each value has one home.

use ranki_model::UiState;
use rune::TextEdit;

use crate::app::{State, View};

/// Builds the saved state from the live window state.
pub fn capture(state: &State) -> UiState {
    let State {
        store: _,
        options,
        save_settings: _,
        scheduler: _,
        sync_at_startup: _,
        startup_sync_result: _,
        shared_update: _,
        started: _,
        system_dark: _,
        reported_dark: _,
        drawn_theme: _,
        system_reduced_motion: _,
        width: _,
        height: _,
        clock: _,
        view,
        previous_view,
        decks: _,
        models: _,
        collection_modified: _,
        collection_checked_at: _,
        stale_external: _,
        toasts: _,
        toast_seq: _,
        toast_stack_expanded: _,
        toast_hold: _,
        help_open: _,
        confirmation: _,
        import_running: _,
        deck_options: _,
        study_ahead: _,
        note_types: _,
        tags: _,
        exam: _,
        decks_ui,
        browse,
        review,
        add,
        statistics: _,
        settings: _,
        sync: _,
        nav,
        images: _,
        wake: _,
        sound: _,
        cards: _,
        expanded,
        selected,
        pending_scene: _,
        last_saved: _,
        pending_ui_write: _,
        save_failed: _,
        filtered_deck: _,
        kit_cache: _,
        startup_load: _,
        scheduler_update: _,
        #[cfg(feature = "frame-hud")]
            hud: _,
    } = state;

    UiState {
        view: (*view).into(),
        previous_view: (*previous_view).into(),
        nav_width: nav.width.or(options.ui_state.nav_width),
        nav_expanded_width: nav.expanded_width(),
        selected_deck: *selected,
        expanded_decks: expanded.iter().cloned().collect(),
        deck_query: decks_ui.search.text.clone(),
        browse_query: browse.search.text.clone(),
        browse_expanded: browse.expanded.iter().cloned().collect(),
        browse_selected: browse.selection.primary().copied(),
        review_all_decks: review.scope_all,
        add_card: add.draft(),
    }
}

/// Applies saved choices to a freshly launched window.
/// Applies saved UI state to a freshly launched window.
///
/// Setting overlays belong to the launchers, which apply them before CLI flags.
/// The app always opens on Decks; the saved view is kept only so other tools can
/// see the last screen.
pub fn restore(state: &mut State, saved: &UiState) {
    state.view = View::Decks;
    state.previous_view = View::Decks;
    state.expanded = saved.expanded_decks.iter().cloned().collect();
    state.selected = saved.selected_deck;
    state.decks_ui.search = TextEdit::new(saved.deck_query.clone());
    state.browse.search = TextEdit::new(saved.browse_query.clone());
    state
        .browse
        .restore_ui(&saved.browse_expanded, saved.browse_selected);
    state.review.scope_all = saved.review_all_decks;
    state.options.ui_state.nav_width = saved.nav_width;
    state.nav.width = saved.nav_width;
    state.nav.set_expanded_width(saved.nav_expanded_width);
    state.add.restore_draft(&saved.add_card);
}
