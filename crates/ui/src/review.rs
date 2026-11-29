//! Study session: card stage, progress, and rating buttons.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{SystemTime, UNIX_EPOCH},
};

use ranki_model::{
    Card, CardQueue, CardType, DeckStats, DeckSteps, Id, Note, Rating,
    StoreError, Timing,
};
use rune::Tx;

use crate::{
    app::{State as AppState, ToastKind, UiAction, View},
    card_view::{self, Side},
    sync,
};

const LEARN_AHEAD_SECS: i64 = 20 * 60;
const DEBOUNCE_SECS: f64 = 0.12;
const MAX_REVIEW_TIME: f64 = 60.0;

/// Which half of the current card is visible.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Question,
    Answer,
}

/// One reversible grade, kept as plain data.
#[derive(Clone, Debug)]
pub struct UndoEntry {
    pub card: Card,
    pub revlog_id: Id,
    pub rating: Rating,
    /// Time the graded card contributed to the session total.
    pub spent: f64,
    /// Whether this grade left the card in the session for another step.
    pub requeued: bool,
}

struct LoadedCard {
    note: Note,
    question: card_view::Rendered,
    answer: card_view::Rendered,
}

/// Everything a study session needs, with no entity or clock handles.
#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "session flags record independent state"
)]
pub struct State {
    pub queue: VecDeque<Card>,
    /// Learning cards waiting for their next step inside this session.
    pub pending: VecDeque<Card>,
    pub seen: HashSet<Id>,
    pub current: Option<Card>,
    pub note: Option<Note>,
    pub question: Option<card_view::Rendered>,
    pub answer: Option<card_view::Rendered>,
    pub phase: Phase,
    pub focused_elapsed: f64,
    pub last_tick: Option<f64>,
    pub last_grade_at: Option<f64>,
    pub answered: usize,
    /// Cards finished for session progress. Learning repeats stay pending.
    pub completed: usize,
    pub session_total: usize,
    pub again_count: usize,
    pub scope_all: bool,
    /// Visible time spent on graded cards, accumulated per answer.
    pub studied: f64,
    pub progress_from: f32,
    pub last_grade: Option<UndoEntry>,
    pub previews: [i32; 4],
    pub animation_seq: u64,
    pub session_dirty: bool,
    /// Whether `begin_session` is active and `end_session` is still owed.
    pub session_open: bool,
    pub steps: DeckSteps,
    pub more_due: bool,
    pub load_errors: usize,
    pub load_error: Option<String>,
    pub learn_ahead_secs: Option<i64>,
    /// Last whole second shown in the completed-session time tile.
    shown_seconds: u64,
}

fn now_secs() -> i64 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    i64::try_from(secs).unwrap_or(0)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "session time is clamped to a non-negative whole second"
)]
fn whole_seconds(seconds: f64) -> u64 {
    if seconds <= 0.0 {
        0
    } else {
        seconds.floor() as u64
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "answer time is capped at the deck's 60 second maximum"
)]
fn answer_millis(elapsed: f64) -> u32 {
    let millis = (elapsed.max(0.0) * 1000.0).round();
    u32::try_from(millis as u64).unwrap_or(u32::MAX)
}

#[expect(
    clippy::integer_division,
    reason = "duration labels divide whole seconds"
)]
fn duration_label(seconds: f64) -> String {
    let total = whole_seconds(seconds);
    if total < 60 {
        return format!("{total}s");
    }
    if total < 3_600 {
        return format!("{}m {}s", total / 60, total % 60);
    }
    format!("{}h {}m", total / 3_600, (total % 3_600) / 60)
}

fn session_progress(completed: usize, total: usize) -> f32 {
    if total == 0 {
        return 0.0;
    }
    let done = f32::from(u16::try_from(completed).unwrap_or(u16::MAX));
    let whole = f32::from(u16::try_from(total).unwrap_or(u16::MAX));
    (done / whole).clamp(0.0, 1.0)
}

fn progress_fraction(state: &AppState) -> f32 {
    session_progress(state.review.completed, state.review.session_total)
}

fn queue_counts(
    current: Option<&Card>,
    queue: &VecDeque<Card>,
    pending: &VecDeque<Card>,
) -> DeckStats {
    let mut counts = DeckStats::default();
    for card in current
        .into_iter()
        .chain(queue.iter())
        .chain(pending.iter())
    {
        counts.total_cards = counts.total_cards.saturating_add(1);
        match card.card_type {
            CardType::New => {
                counts.new_cards = counts.new_cards.saturating_add(1);
            }
            CardType::Learning | CardType::Relearning => {
                counts.learning_cards = counts.learning_cards.saturating_add(1);
            }
            CardType::Review => {
                counts.review_cards = counts.review_cards.saturating_add(1);
            }
        }
    }
    counts
}

fn session_elapsed(state: &AppState) -> f64 {
    let live = if state.review.current.is_some() {
        state.review.focused_elapsed
    } else {
        0.0
    };
    state.review.studied + live
}

fn session_complete(state: &AppState) -> bool {
    state.view == View::Review
        && state.review.current.is_none()
        && state.review.answered > 0
}

const fn rating_name(rating: Rating) -> &'static str {
    match rating {
        Rating::Again => "Again",
        Rating::Hard => "Hard",
        Rating::Good => "Good",
        Rating::Easy => "Easy",
    }
}

fn summary_title(answered: usize) -> String {
    match answered {
        0 => String::from("Nothing due"),
        1 => String::from("One card reviewed"),
        _ => format!("{answered} cards reviewed"),
    }
}

fn skipped_copy(load_errors: usize) -> String {
    if load_errors == 1 {
        String::from("1 card was skipped.")
    } else {
        format!("{load_errors} cards were skipped.")
    }
}

fn record_write(state: &mut AppState) {
    if let Ok(stamp) = state.store.collection_modified() {
        state.collection_modified = stamp;
    }
    state.statistics.mark_stale();
    state.decks_ui.mark_stale();
}

fn sync_after_session(state: &mut AppState, tx: &mut Tx) {
    if !state.sync.auto_disabled
        && state.options.sync.enabled
        && state.options.sync.auto
        && state.sync.signed_in
    {
        end_store_session(state);
        sync::handle(state, UiAction::SyncNow, tx);
    }
}

fn begin_store_session(state: &mut AppState) -> Result<(), StoreError> {
    if state.review.session_open {
        return Ok(());
    }
    state.store.begin_session()?;
    state.review.session_open = true;
    Ok(())
}

fn reopen_store_session(state: &mut AppState) -> bool {
    match begin_store_session(state) {
        Ok(()) => true,
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not reopen study session: {error}"),
            );
            false
        }
    }
}

/// Releases the store session once, when one is open.
pub fn end_store_session(state: &mut AppState) {
    if !state.review.session_open {
        return;
    }
    state.review.session_open = false;
    state.store.end_session();
}

fn timing(state: &AppState, now: i64) -> Timing {
    state.store.timing(now).unwrap_or_else(|_| {
        Timing::v1(now, state.store.collection_created().unwrap_or(0))
    })
}

/// Starts a session for one deck, or every deck when `deck` is `None`.
pub fn start(state: &mut AppState, deck: Option<Id>, tx: &mut Tx) {
    let scope_all = deck.is_none();
    if let Err(error) = begin_store_session(state) {
        state.toast(
            ToastKind::Error,
            format!("Could not open study session: {error}"),
        );
        return;
    }
    let session_open = state.review.session_open;
    state.review = State {
        scope_all,
        session_open,
        ..State::default()
    };
    if let Some(id) = deck
        && state.decks.iter().any(|item| item.id == id)
    {
        state.selected = Some(id);
    }
    let scope = if scope_all { None } else { deck };
    let now = now_secs();
    state.review.learn_ahead_secs = state.store.learn_ahead_secs().ok();
    match state
        .store
        .due_cards(scope, state.options.review_batch_size, now)
    {
        Ok(cards) => seed_session(state, cards),
        Err(error) => {
            state.review.load_error = Some(error.to_string());
            state.toast(
                ToastKind::Error,
                format!("Could not load cards: {error}"),
            );
        }
    }
    state.goto(View::Review, tx);
    ensure_current(state);
}

fn seed_session(state: &mut AppState, cards: Vec<Card>) {
    for card in cards {
        if card.queue == CardQueue::Learning {
            insert_pending(&mut state.review.pending, card);
        } else {
            state.review.queue.push_back(card);
        }
    }
    state.review.session_total = state
        .review
        .queue
        .len()
        .saturating_add(state.review.pending.len());
}

const fn pending_key(card: &Card) -> (bool, i64) {
    (card.reps == 0, card.due)
}

fn insert_pending(pending: &mut VecDeque<Card>, card: Card) {
    let index = pending
        .partition_point(|entry| pending_key(entry) < pending_key(&card));
    pending.insert(index, card);
}

fn requeue_learning(state: &mut AppState, mut card: Card) {
    let cutoff = now_secs().saturating_add(
        state.review.learn_ahead_secs.unwrap_or(LEARN_AHEAD_SECS),
    );
    if card.due <= cutoff
        && state.review.queue.is_empty()
        && let Some(next) = state.review.pending.front()
        && next.due >= card.due
        && next.due.saturating_add(1) < cutoff
    {
        card.due = next.due.saturating_add(1);
    }
    insert_pending(&mut state.review.pending, card);
}

/// Restarts the session the summary just ended, with the same scope.
pub fn study_again(state: &mut AppState, tx: &mut Tx) {
    let deck = if state.review.scope_all {
        None
    } else {
        state
            .selected
            .filter(|id| state.decks.iter().any(|d| d.id == *id))
    };
    start(state, deck, tx);
}

/// Moves to the next deck with cards due, matching the `n` shortcut.
pub fn next_deck(state: &mut AppState, tx: &mut Tx) {
    let now = now_secs();
    let totals = state
        .store
        .deck_stats(now)
        .ok()
        .map(|rows| rows.into_iter().collect::<HashMap<_, _>>());
    let next = state.decks.iter().find_map(|deck| {
        if state.selected == Some(deck.id) {
            return None;
        }
        let counts = match &totals {
            Some(by_id) => by_id.get(&deck.id).copied().unwrap_or_default(),
            None => state.store.stats(Some(deck.id), now).ok()?,
        };
        let due = counts
            .new_cards
            .saturating_add(counts.learning_cards)
            .saturating_add(counts.review_cards);
        (due > 0).then_some(deck.id)
    });
    if let Some(id) = next {
        start(state, Some(id), tx);
    }
}

/// Leaves the study screen and clears everything owned by the session.
pub fn end(state: &mut AppState, tx: &mut Tx) {
    end_store_session(state);
    state.review.queue.clear();
    state.review.pending.clear();
    state.review.current = None;
    state.review.note = None;
    state.review.question = None;
    state.review.answer = None;
    state.review.last_grade = None;
    state.review.session_dirty = false;
    state.review.phase = Phase::Question;
    state.review.last_tick = None;
    state.goto(View::Decks, tx);
}

fn take_due_learning(
    pending: &mut VecDeque<Card>,
    cutoff: i64,
) -> Option<Card> {
    let index = pending.iter().position(|card| {
        card.queue == CardQueue::Learning && card.due <= cutoff
    })?;
    if index == 0 {
        pending.pop_front()
    } else {
        pending.remove(index)
    }
}

fn take_learning_card(state: &mut AppState, cutoff: i64) -> bool {
    let Some(card) = take_due_learning(&mut state.review.pending, cutoff)
    else {
        return false;
    };
    state.review.seen.remove(&card.id);
    if !load_card(state, &card) {
        state.review.load_errors = state.review.load_errors.saturating_add(1);
    }
    true
}

#[expect(
    clippy::excessive_nesting,
    reason = "queue selection mirrors the old Anki dispatcher"
)]
fn ensure_current(state: &mut AppState) {
    let now = now_secs();
    while state.review.current.is_none() && take_learning_card(state, now) {}
    while state.review.current.is_none()
        && let Some(card) = state.review.queue.pop_front()
    {
        if state.review.seen.contains(&card.id) {
            continue;
        }
        state.review.seen.insert(card.id);
        if !load_card(state, &card) {
            state.review.load_errors =
                state.review.load_errors.saturating_add(1);
            continue;
        }
        break;
    }
    let ahead = now.saturating_add(
        state.review.learn_ahead_secs.unwrap_or(LEARN_AHEAD_SECS),
    );
    while state.review.current.is_none() && take_learning_card(state, ahead) {}

    if state.review.current.is_none() {
        state.review.question = None;
        state.review.answer = None;
        state.review.note = None;
        state.review.progress_from = progress_fraction(state);
        if state.review.load_error.is_none() {
            let scope = if state.review.scope_all {
                None
            } else {
                state.selected
            };
            state.review.more_due = state
                .store
                .due_cards(scope, 1, now_secs())
                .is_ok_and(|cards| !cards.is_empty());
        }
        state.decks_ui.mark_stale();
    }
}

fn render_state(state: &mut AppState, card: &Card) -> Option<LoadedCard> {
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

fn load_card(state: &mut AppState, card: &Card) -> bool {
    let Some(loaded) = render_state(state, card) else {
        return false;
    };
    apply_loaded(state, card, loaded);
    true
}

fn refresh_previews(state: &mut AppState) {
    let Some(card) = state.review.current.clone() else {
        return;
    };
    let now = now_secs();
    let timing = timing(state, now);
    let last_review = state.store.last_review_secs(card.id).unwrap_or(None);
    let scheduler = state.scheduler.with_steps(&state.review.steps);
    state.review.previews =
        scheduler.preview_all_timed(&card, &timing, last_review);
}

fn apply_loaded(state: &mut AppState, card: &Card, loaded: LoadedCard) {
    state.review.phase = Phase::Question;
    state.review.current = Some(card.clone());
    state.review.note = Some(loaded.note);
    state.review.question = Some(loaded.question);
    state.review.answer = Some(loaded.answer);
    state.review.last_tick = Some(state.clock);
    state.review.steps =
        state.store.deck_steps(card.deck_id).unwrap_or_default();
    refresh_previews(state);
}

/// Shows the answer, or grades `Good` when the answer is already visible.
pub fn reveal(state: &mut AppState, tx: &mut Tx) {
    if state.view != View::Review || state.review.current.is_none() {
        return;
    }
    match state.review.phase {
        Phase::Question => {
            state.review.phase = Phase::Answer;
            state.review.last_tick = Some(state.clock);
            tx.scroll_into_view("review-answer");
        }
        Phase::Answer => grade(state, Rating::Good, tx),
    }
}

/// The `r` shortcut flips the stage without grading.
pub fn toggle_reveal(state: &mut AppState, tx: &mut Tx) {
    if state.view != View::Review || state.review.current.is_none() {
        return;
    }
    let revealing = state.review.phase == Phase::Question;
    state.review.phase = match state.review.phase {
        Phase::Question => Phase::Answer,
        Phase::Answer => Phase::Question,
    };
    if revealing {
        tx.scroll_into_view("review-answer");
    }
    state.review.last_tick = Some(state.clock);
}

#[expect(
    clippy::too_many_lines,
    reason = "one grade writes one review and advances the queue"
)]
pub fn grade(state: &mut AppState, rating: Rating, tx: &mut Tx) {
    if state.view != View::Review {
        return;
    }
    if state.review.phase != Phase::Answer {
        reveal(state, tx);
        return;
    }
    let Some(current) = state.review.current.clone() else {
        return;
    };
    if state
        .review
        .last_grade_at
        .is_some_and(|last| state.clock - last < DEBOUNCE_SECS)
    {
        return;
    }
    let card = state
        .store
        .card(current.id)
        .ok()
        .flatten()
        .unwrap_or(current);
    let max_taken = state.store.max_taken_secs(card.deck_id).unwrap_or(60);
    let scheduler = state
        .scheduler
        .with_steps(&state.review.steps)
        .with_max_taken_secs(max_taken);
    let now = now_secs();
    let timing = timing(state, now);
    let last_review = state.store.last_review_secs(card.id).unwrap_or(None);
    let answer_ms = answer_millis(state.review.focused_elapsed);
    let Some(decision) = scheduler.schedule_timed(
        &card,
        rating,
        &timing,
        last_review,
        answer_ms,
    ) else {
        state.toast(
            ToastKind::Error,
            "This card is no longer due. Refresh the collection.",
        );
        state.review.phase = Phase::Question;
        state.review.last_tick = Some(state.clock);
        return;
    };
    let before = progress_fraction(state);
    let log_id = match state.store.apply_review(&decision) {
        Ok(id) => id,
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not save review: {error}"),
            );
            return;
        }
    };

    state.review.animation_seq = state.review.animation_seq.wrapping_add(1);
    record_write(state);
    state.review.answered = state.review.answered.saturating_add(1);
    if rating == Rating::Again {
        state.review.again_count = state.review.again_count.saturating_add(1);
    }
    state.review.progress_from = before;
    state.review.studied += state.review.focused_elapsed;
    let requeued = decision.card.queue == CardQueue::Learning;
    if !requeued {
        state.review.completed = state.review.completed.saturating_add(1);
    }
    state.review.last_grade = Some(UndoEntry {
        card,
        revlog_id: log_id,
        rating,
        spent: state.review.focused_elapsed,
        requeued,
    });
    if requeued {
        state.review.seen.remove(&decision.card.id);
        requeue_learning(state, decision.card);
    }
    state.review.focused_elapsed = 0.0;
    state.review.current = None;
    state.review.note = None;
    state.review.question = None;
    state.review.answer = None;
    state.review.last_grade_at = Some(state.clock);
    state.review.last_tick = None;
    ensure_current(state);
    if session_complete(state) {
        state.review.session_dirty = true;
        end_store_session(state);
        sync_after_session(state, tx);
    }
}

/// Reverses the last grade and restores the card that was on the stage.
#[expect(
    clippy::excessive_nesting,
    clippy::too_many_lines,
    reason = "undo restores the previous stage, queue, and store session in one step"
)]
pub fn undo_grade(state: &mut AppState, tx: &mut Tx) {
    if state.view != View::Review {
        return;
    }
    let Some(entry) = state.review.last_grade.clone() else {
        return;
    };
    let was_summary = session_complete(state);
    if was_summary && !reopen_store_session(state) {
        return;
    }
    match state.store.undo_review(&entry.card, entry.revlog_id) {
        Ok(false) => {
            if was_summary {
                end_store_session(state);
            }
            state.review.last_grade = None;
            state.toast(ToastKind::Error, "That review is already gone");
        }
        Ok(true) => {
            record_write(state);
            let before = progress_fraction(state);
            state.review.last_grade = None;
            if state.review.session_dirty {
                state.review.session_dirty = false;
                sync_after_session(state, tx);
            }
            if was_summary && !reopen_store_session(state) {
                return;
            }
            state.review.answered = state.review.answered.saturating_sub(1);
            if entry.rating == Rating::Again {
                state.review.again_count =
                    state.review.again_count.saturating_sub(1);
            }
            state.review.progress_from = before;
            if let Some(current) = state.review.current.clone() {
                state.review.seen.remove(&current.id);
                state.review.pending.retain(|card| card.id != current.id);
                if current.id != entry.card.id {
                    if current.queue == CardQueue::Learning {
                        insert_pending(&mut state.review.pending, current);
                    } else {
                        state.review.queue.push_front(current);
                    }
                }
            }
            state.review.pending.retain(|card| card.id != entry.card.id);
            if !entry.requeued {
                state.review.completed =
                    state.review.completed.saturating_sub(1);
            }
            state.review.seen.remove(&entry.card.id);
            let Some(restored) = state.store.card(entry.card.id).ok().flatten()
            else {
                state.toast(
                    ToastKind::Error,
                    "Could not reload the undone card",
                );
                return;
            };
            let Some(loaded) = render_state(state, &restored) else {
                return;
            };
            state.review.animation_seq =
                state.review.animation_seq.wrapping_add(1);
            apply_loaded(state, &restored, loaded);
            state.review.last_grade_at = None;
            state.review.focused_elapsed = entry.spent;
            state.review.studied =
                (state.review.studied - entry.spent).max(0.0);
        }
        Err(error) => {
            if was_summary {
                end_store_session(state);
            }
            state.toast(ToastKind::Error, format!("Could not undo: {error}"));
        }
    }
}

/// Advances the visible study clock. Returns true when a displayed counter
/// changed, so the app can request another poll for the summary time tile.
pub fn tick(state: &mut AppState, now: f64) -> bool {
    let Some(last) = state.review.last_tick else {
        state.review.last_tick = Some(now);
        return false;
    };
    let delta = (now - last).max(0.0);
    state.review.last_tick = Some(now);
    if state.view == View::Review && state.review.current.is_some() {
        state.review.focused_elapsed =
            (state.review.focused_elapsed + delta).min(MAX_REVIEW_TIME);
    }
    let seconds = whole_seconds(session_elapsed(state));
    let changed = seconds != state.review.shown_seconds;
    state.review.shown_seconds = seconds;
    changed && session_complete(state)
}

#[expect(
    clippy::needless_pass_by_value,
    clippy::wildcard_enum_match_arm,
    reason = "review actions arrive by value from the app dispatcher"
)]
pub fn handle(state: &mut AppState, action: UiAction, tx: &mut Tx) {
    if state.view != View::Review && action != UiAction::NextDeck {
        return;
    }
    match action {
        UiAction::Reveal => reveal(state, tx),
        UiAction::Space => {
            let caught_up = state.review.current.is_none()
                && (session_complete(state)
                    || (state.review.answered == 0
                        && state.review.load_errors == 0
                        && state.review.load_error.is_none()));
            let settled = state
                .review
                .last_grade_at
                .is_none_or(|last| state.clock - last >= DEBOUNCE_SECS);
            if caught_up && settled {
                end(state, tx);
            } else {
                reveal(state, tx);
            }
        }
        UiAction::Grade(rating) => grade(state, rating, tx),
        UiAction::Retry => toggle_reveal(state, tx),
        UiAction::Undo => undo_grade(state, tx),
        UiAction::StudyAgain => {
            if state.review.current.is_none()
                && (state.review.answered > 0
                    || state.review.load_errors > 0
                    || state.review.load_error.is_some())
            {
                study_again(state, tx);
            }
        }
        UiAction::EndSession => end(state, tx),
        UiAction::NextDeck => next_deck(state, tx),
        _ => {}
    }
}

mod view;

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        sync::{Arc, Mutex},
    };

    use ranki_model::{
        Card, CardQueue, CardType, Id, NewNote, StockModelKind, Store, UiView,
    };
    use rune::{Env, Runtime};

    use super::{end, start, take_due_learning};
    use crate::{
        Options,
        app::{self, Launch, State, View},
    };

    #[test]
    fn ending_a_session_saves_the_decks_screen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("collection.anki2");
        let mut store =
            ranki_storage::Collection::create(&path).expect("create");
        let model = store.ensure_model(StockModelKind::Basic).expect("model");
        let deck = store.create_deck("Seeded").expect("deck");
        let note = NewNote {
            model_id: model.id,
            deck_id: deck.id,
            fields: vec!["Question?".to_owned(), "Answer!".to_owned()],
            tags: Vec::new(),
        };
        store.add_note(&note).expect("note");

        let saved = Arc::new(Mutex::new(None));
        let capture = Arc::clone(&saved);
        let state = State::launch(Launch {
            store: Box::new(store),
            options: Options::default(),
            save_settings: Arc::new(move |settings| {
                *capture.lock().expect("save lock") =
                    Some(settings.ui_state.view);
                Ok(())
            }),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
        });
        let mut rt = Runtime::new(
            state,
            app::view,
            (1280.0, 800.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.update(|state, tx| start(state, None, tx));
        assert_eq!(rt.state.view, View::Review);
        rt.update(end);
        assert_eq!(rt.state.view, View::Decks);
        assert!(rt.state.review.queue.is_empty());
        assert_eq!(*saved.lock().expect("saved view"), Some(UiView::Decks));
    }

    #[test]
    fn take_due_learning_removes_a_middle_match_and_keeps_order() {
        let mut pending = VecDeque::new();
        for index in 1..=256_i64 {
            pending.push_back(Card {
                id: index,
                note_id: index,
                deck_id: 1,
                ordinal: 0,
                modified: 0,
                usn: 0,
                card_type: CardType::Learning,
                queue: CardQueue::Learning,
                due: 2_000 + index,
                interval: 0,
                factor: 0,
                reps: 1,
                lapses: 0,
                left: 1,
                original_due: 0,
                original_deck_id: 0,
                flags: 0,
                data: String::new(),
            });
        }

        if let Some(card) = pending.get_mut(128) {
            card.due = 1_000;
        }

        let taken = take_due_learning(&mut pending, 1_500).expect("due card");
        assert_eq!(taken.id, 129);
        let ids: Vec<Id> = pending.iter().map(|card| card.id).collect();
        let mut expected: Vec<Id> = (1..=256).collect();
        expected.remove(128);
        assert_eq!(ids, expected, "pending order changed");

        pending.front_mut().expect("front").due = 1_000;
        let front = take_due_learning(&mut pending, 1_500).expect("front card");
        assert_eq!(front.id, 1);
        assert_eq!(pending.front().map(|card| card.id), Some(2));
        assert!(take_due_learning(&mut pending, 1_500).is_none());
    }
}
