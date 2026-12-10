//! Loading a card's note and its rendered question and answer.

use ranki_model::{Card, Note};

use crate::{
    app::{State as AppState, ToastKind},
    card_view::{self, Side},
};

use super::{Phase, progress::now_secs, store::timing, typing};

pub(super) struct LoadedCard {
    note: Note,
    question: card_view::Rendered,
    answer: card_view::Rendered,
}

pub(super) fn load_card(state: &mut AppState, card: &Card) -> bool {
    let Some(loaded) = render_state(state, card) else {
        return false;
    };
    apply_loaded(state, card, loaded);
    true
}

/// Reads one card's note and renders both sides, reporting what is missing.
pub(super) fn render_state(
    state: &mut AppState,
    card: &Card,
) -> Option<LoadedCard> {
    let Ok(Some(note)) = state.store.note(card.note_id) else {
        state.toast(
            ToastKind::Error,
            "This card's note cannot be read. Refresh the collection.",
        );
        return None;
    };
    let Some(model) = state
        .models
        .iter()
        .find(|model| model.id == note.model_id)
        .cloned()
    else {
        state.toast(
            ToastKind::Error,
            "This card's note type is missing. Refresh the collection.",
        );
        return None;
    };
    let media_dir = state.options.paths.media_dir.clone();
    let question = card_view::render(
        &mut state.cards,
        &model,
        &note,
        card,
        Side::Question,
        &media_dir,
    );
    let answer = card_view::render(
        &mut state.cards,
        &model,
        &note,
        card,
        Side::Answer,
        &media_dir,
    );
    Some(LoadedCard {
        note,
        question,
        answer,
    })
}

fn refresh_previews(state: &mut AppState) {
    let Some(card) = state.review.current.clone() else {
        return;
    };
    let now = now_secs();
    let timing = timing(state, now);
    let last_review = state.store.last_review_secs(card.id).unwrap_or(None);
    let scheduler = ranki_core::scheduler_for_card(
        &state.scheduler,
        state.store.as_ref(),
        &card,
        &timing,
    );
    state.review.previews =
        scheduler.preview_all_timed(&card, &timing, last_review);
}

/// Plays a shown side's sounds, unless its deck preset turns autoplay
/// off. Clicking a sound row keeps working either way.
pub(super) fn autoplay(
    state: &AppState,
    rendered: &card_view::Rendered,
    deck_id: ranki_model::Id,
) {
    let disabled = matches!(
        state.store.preset_for_deck(deck_id),
        Ok(Some(preset)) if preset.disable_autoplay
    );
    if disabled {
        return;
    }
    for media in &rendered.media {
        if media.kind == card_view::MediaKind::Sound
            && let Some(path) = card_view::media_path(
                &state.options.paths.media_dir,
                &media.name,
            )
        {
            state.sound.play_queued(&path);
        }
    }
}
pub(super) fn apply_loaded(
    state: &mut AppState,
    card: &Card,
    loaded: LoadedCard,
) {
    state.review.phase = Phase::Question;
    autoplay(state, &loaded.question, card.deck_id);
    state.review.current = Some(card.clone());
    state.review.note = Some(loaded.note);
    state.review.question = Some(loaded.question);
    state.review.answer = Some(loaded.answer);
    typing::reset(state);
    state.review.last_tick = Some(state.clock);
    refresh_previews(state);
}

/// Drops the rendered sides so nothing stale shows on an empty stage.
pub(super) fn clear_stage(state: &mut AppState) {
    // The sound was the card's, and the card just left the stage.
    state.sound.stop();
    state.review.question = None;
    state.review.answer = None;
    state.review.note = None;
}
