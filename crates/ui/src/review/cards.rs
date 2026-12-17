use ranki_model::{Card, Note};

use crate::{
    app::{State as AppState, ToastKind, now_secs},
    card_view::{self, Side},
};

use super::{Phase, store::timing, typing};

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
    let question = state.cards.render(
        card_view::CardView::new(&model, &note).card(card, Side::Question),
    );
    let answer = state.cards.render(
        card_view::CardView::new(&model, &note).card(card, Side::Answer),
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
    let scheduler =
        ranki_core::StoreScheduler::new(&state.scheduler, state.store.as_ref())
            .for_card(&card, &timing);
    state.review.previews = scheduler.preview_all_timed(
        &card,
        ranki_core::ReviewTime::new(timing, last_review),
    );
}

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

pub(super) fn clear_stage(state: &mut AppState) {
    state.sound.stop();
    state.review.question = None;
    state.review.answer = None;
    state.review.note = None;
}
