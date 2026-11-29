//! Study settings: presets, leeches, rollover, and answer keys.

use ranki_model::{DeckPreset, Id, LeechAction, Rating};
use rune::TextEdit;

use crate::app::{
    self, EXTERNAL_CHANGE_MESSAGE, State as AppState, ToastKind, is_single_key,
};

pub const RATINGS: [(Rating, &str); 4] = [
    (Rating::Again, "Again"),
    (Rating::Hard, "Hard"),
    (Rating::Good, "Good"),
    (Rating::Easy, "Easy"),
];
pub const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
pub const EASY_AMOUNTS: [f32; 3] = [0.0, 0.5, 1.0];

const MAX_KEY_CHARS: usize = 24;
const MAX_LEECH_THRESHOLD: u32 = 9999;

/// Cached values for the study panel. Refreshed when the screen opens.
#[derive(Default)]
pub struct State {
    pub loaded: bool,
    pub presets: Vec<DeckPreset>,
    pub preset_id: Option<Id>,
    pub rollover: u8,
    pub answer_fields: [TextEdit; 4],
}

/// Rating's slot in the answer key fields.
const fn index(rating: Rating) -> usize {
    match rating {
        Rating::Again => 0,
        Rating::Hard => 1,
        Rating::Good => 2,
        Rating::Easy => 3,
    }
}

/// The answer field for one rating slot.
#[must_use]
#[expect(
    clippy::indexing_slicing,
    reason = "rating slots are the four fixed answer fields"
)]
pub const fn answer_field(state: &AppState, slot: usize) -> &TextEdit {
    &state.settings.answer_fields[slot]
}

/// Mutable answer field for one rating slot.
#[expect(
    clippy::indexing_slicing,
    reason = "rating slots are the four fixed answer fields"
)]
pub const fn answer_field_mut(
    state: &mut AppState,
    slot: usize,
) -> &mut TextEdit {
    &mut state.settings.answer_fields[slot]
}

/// The preset shown by the study panel.
#[must_use]
pub fn selected_preset(state: &AppState) -> Option<&DeckPreset> {
    state
        .settings
        .presets
        .iter()
        .find(|preset| Some(preset.id) == state.settings.preset_id)
}

/// Reads the presets, rollover hour, and answer keys when the screen opens.
pub fn refresh(state: &mut AppState) {
    match state.store.deck_presets() {
        Ok(presets) => state.settings.presets = presets,
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not load study options: {error}"),
            );
        }
    }
    if !state
        .settings
        .presets
        .iter()
        .any(|preset| Some(preset.id) == state.settings.preset_id)
    {
        state.settings.preset_id = state
            .settings
            .presets
            .iter()
            .find(|preset| preset.id == 1)
            .or_else(|| state.settings.presets.first())
            .map(|preset| preset.id);
    }
    match state.store.anki_config() {
        Ok(config) => state.settings.rollover = config.rollover.min(23),
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not load rollover hour: {error}"),
            );
        }
    }
    for (rating, _) in RATINGS {
        let key = state.options.study.answer_key(rating).to_owned();
        *answer_field_mut(state, index(rating)) = TextEdit::new(key);
    }
    state.settings.loaded = true;
}

/// Blocks writes after an outside change until the collection is reloaded.
fn stale(state: &mut AppState) -> bool {
    if state.stale_external {
        state.toast(ToastKind::Error, EXTERNAL_CHANGE_MESSAGE);
        return true;
    }
    false
}

fn persist_options(state: &mut AppState) {
    if let Err(error) = (state.save_settings)(&state.options) {
        state.toast(
            ToastKind::Error,
            format!("Could not save study options: {error}"),
        );
    }
}

fn write_preset(state: &mut AppState, preset: &DeckPreset) {
    if selected_preset(state) == Some(preset) || stale(state) {
        return;
    }
    match state.store.write_preset(preset) {
        Ok(()) => {
            app::note_collection_change(state);
            if let Ok(presets) = state.store.deck_presets() {
                state.settings.presets = presets;
            }
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not save study options: {error}"),
            );
        }
    }
}

/// Selects which preset the panel edits.
pub fn select_preset(state: &mut AppState, id: Id) {
    if state.settings.presets.iter().any(|preset| preset.id == id) {
        state.settings.preset_id = Some(id);
    }
}

/// Selects a preset by its position in the segmented control.
pub fn select_preset_at(state: &mut AppState, ids: &[Id], index: usize) {
    let Some(id) = ids.get(index).copied() else {
        return;
    };
    select_preset(state, id);
}

/// Turns leech marking on or off for future reviews.
pub fn set_leech_enabled(state: &mut AppState, enabled: bool) {
    if state.options.study.leech_enabled == enabled {
        return;
    }
    state.options.study.leech_enabled = enabled;
    persist_options(state);
}

/// Sets the number of Again presses that marks a review card as a leech.
pub fn set_leech_threshold(state: &mut AppState, threshold: u32) {
    let Some(mut preset) = selected_preset(state).cloned() else {
        return;
    };
    preset.leech_threshold = threshold.clamp(1, MAX_LEECH_THRESHOLD);
    write_preset(state, &preset);
}

/// Chooses tagging or suspending when a card becomes a leech.
pub fn set_leech_action(state: &mut AppState, action: LeechAction) {
    let Some(mut preset) = selected_preset(state).cloned() else {
        return;
    };
    preset.leech_action = action;
    write_preset(state, &preset);
}

/// Sets one weekday's easy-day percentage, from 0 to 7 for Mon to Sun.
pub fn set_easy_day(state: &mut AppState, day: usize, value: f32) {
    if day >= DAYS.len() {
        return;
    }
    let Some(mut preset) = selected_preset(state).cloned() else {
        return;
    };
    if preset.easy_days_percentages.len() < DAYS.len() {
        preset.easy_days_percentages.resize(DAYS.len(), 1.0);
    }
    if let Some(percent) = preset.easy_days_percentages.get_mut(day) {
        *percent = value.clamp(0.0, 1.0);
    }
    write_preset(state, &preset);
}

/// Sets an easy-day value by its position in the segmented control.
pub fn set_easy_amount(state: &mut AppState, day: usize, index: usize) {
    let Some(amount) = EASY_AMOUNTS.get(index).copied() else {
        return;
    };
    set_easy_day(state, day, amount);
}

/// Sets the collection-wide hour at which the next Anki day starts.
pub fn set_rollover(state: &mut AppState, hour: u8) {
    let bounded_hour = hour.min(23);
    if bounded_hour == state.settings.rollover || stale(state) {
        return;
    }
    match state.store.set_rollover(bounded_hour) {
        Ok(()) => {
            state.settings.rollover = bounded_hour;
            app::note_collection_change(state);
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not save rollover hour: {error}"),
            );
        }
    }
}

/// Whether a key can be saved and matched.
fn usable_key(key: &str) -> bool {
    key.is_empty()
        || (key.chars().count() <= MAX_KEY_CHARS && is_single_key(key))
}

/// Saves one answer key while its field is being edited.
pub fn set_answer_key(state: &mut AppState, rating: Rating, key: &str) {
    let trimmed = key.trim();
    if !usable_key(trimmed) {
        return;
    }
    let saved_key = trimmed.to_owned();
    let slot = index(rating);
    let previous = state.options.study.answer_key(rating).to_owned();
    let taken = !saved_key.is_empty()
        && RATINGS.iter().any(|(other, _)| {
            *other != rating
                && state
                    .options
                    .study
                    .answer_key(*other)
                    .trim()
                    .eq_ignore_ascii_case(&saved_key)
        });
    if taken {
        state.toast(
            ToastKind::Error,
            "That key is already used by another answer",
        );
        *answer_field_mut(state, slot) = TextEdit::new(previous);
        return;
    }
    if saved_key == previous {
        return;
    }
    state.options.study.set_answer_key(rating, saved_key);
    persist_options(state);
}

/// Rejects a draft answer key when its field is committed.
pub fn commit_answer_key(state: &mut AppState, rating: Rating, key: &str) {
    let trimmed = key.trim();
    if usable_key(trimmed) {
        return;
    }
    let slot = index(rating);
    let previous = state.options.study.answer_key(rating).to_owned();
    state.toast(ToastKind::Error, "Use one key, with optional modifiers.");
    *answer_field_mut(state, slot) = TextEdit::new(previous);
}

/// The segment index for a stored easy-day percentage.
#[must_use]
pub const fn easy_day_choice(value: f32) -> usize {
    if value < 0.25 {
        0
    } else if value < 0.75 {
        1
    } else {
        2
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use ranki_model::{LeechAction, Rating, StockModelKind, Store};
    use rune::TextEdit;

    use super::{
        commit_answer_key, refresh, select_preset, select_preset_at,
        set_answer_key, set_easy_day, set_leech_action, set_leech_enabled,
        set_leech_threshold, set_rollover,
    };
    use crate::app::{Launch, State};

    fn seeded() -> (tempfile::TempDir, State) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("collection.anki2");
        let mut store =
            ranki_storage::Collection::create(&path).expect("create");
        store.ensure_model(StockModelKind::Basic).expect("model");
        store.create_deck("Seeded").expect("deck");
        let state = State::launch(Launch {
            store: Box::new(store),
            options: crate::Options::default(),
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
        });
        (dir, state)
    }

    #[test]
    fn opening_the_screen_loads_presets_and_answer_keys() {
        let (_dir, mut state) = seeded();
        refresh(&mut state);
        assert!(state.settings.loaded);
        assert!(state.settings.preset_id.is_some());
        assert_eq!(state.settings.answer_fields[0].text, "1");
        assert_eq!(state.settings.answer_fields[3].text, "4");
    }

    #[test]
    fn study_changes_reach_the_store_and_the_settings_saver() {
        let (_dir, mut state) = seeded();
        refresh(&mut state);
        let id = state.settings.preset_id.expect("selected preset");

        set_leech_enabled(&mut state, false);
        assert!(!state.options.study.leech_enabled);
        set_leech_threshold(&mut state, 12);
        set_leech_action(&mut state, LeechAction::Suspend);
        set_easy_day(&mut state, 0, 0.0);
        set_easy_day(&mut state, 6, 0.5);

        let preset = state
            .store
            .deck_presets()
            .expect("presets")
            .into_iter()
            .find(|preset| preset.id == id)
            .expect("written preset");
        assert_eq!(preset.leech_threshold, 12);
        assert_eq!(preset.leech_action, LeechAction::Suspend);
        assert_eq!(preset.easy_days_percentages[0], 0.0);
        assert_eq!(preset.easy_days_percentages[6], 0.5);

        set_rollover(&mut state, 6);
        assert_eq!(state.store.anki_config().expect("config").rollover, 6);
        assert_eq!(state.settings.rollover, 6);

        set_answer_key(&mut state, Rating::Again, "q");
        assert_eq!(state.options.study.answer_key(Rating::Again), "q");
        set_answer_key(&mut state, Rating::Hard, "Q");
        assert_eq!(state.options.study.answer_key(Rating::Hard), "2");
        assert!(
            state.toasts.iter().any(|toast| toast.text
                == "That key is already used by another answer")
        );
    }

    #[test]
    fn an_answer_key_must_be_one_key() {
        let (_dir, mut state) = seeded();
        refresh(&mut state);

        state.settings.answer_fields[0] = TextEdit::new("1a");
        set_answer_key(&mut state, Rating::Again, "1a");
        assert_eq!(state.options.study.answer_key(Rating::Again), "1");
        assert_eq!(state.settings.answer_fields[0].text, "1a");
        assert!(state.toasts.is_empty());

        commit_answer_key(&mut state, Rating::Again, "1a");
        assert_eq!(state.settings.answer_fields[0].text, "1");
        assert!(state.toasts.iter().any(|toast| {
            toast.text == "Use one key, with optional modifiers."
        }));

        let long = "control+shift+option+pageup";
        state.settings.answer_fields[0] = TextEdit::new(long);
        set_answer_key(&mut state, Rating::Again, long);
        assert_eq!(state.options.study.answer_key(Rating::Again), "1");
        commit_answer_key(&mut state, Rating::Again, long);
        assert_eq!(state.settings.answer_fields[0].text, "1");

        set_answer_key(&mut state, Rating::Again, "ctrl+shift+a");
        assert_eq!(
            state.options.study.answer_key(Rating::Again),
            "ctrl+shift+a"
        );
        set_answer_key(&mut state, Rating::Again, "esc");
        assert_eq!(state.options.study.answer_key(Rating::Again), "esc");
    }

    #[test]
    fn typing_a_modified_key_keeps_the_draft_until_it_is_complete() {
        let (_dir, mut state) = seeded();
        refresh(&mut state);

        for key in [
            "c",
            "ct",
            "ctr",
            "ctrl",
            "ctrl+",
            "ctrl+s",
            "ctrl+sh",
            "ctrl+shi",
            "ctrl+shift",
            "ctrl+shift+",
            "ctrl+shift+a",
        ] {
            state.settings.answer_fields[0] = TextEdit::new(key);
            set_answer_key(&mut state, Rating::Again, key);
            assert_eq!(state.settings.answer_fields[0].text, key);
        }
        assert_eq!(
            state.options.study.answer_key(Rating::Again),
            "ctrl+shift+a"
        );

        commit_answer_key(&mut state, Rating::Again, "ctrl+shift+a");
        assert_eq!(state.settings.answer_fields[0].text, "ctrl+shift+a");
        assert!(state.toasts.is_empty());
    }

    #[test]
    fn changing_the_selected_preset_switches_the_edited_preset() {
        let (_dir, mut state) = seeded();
        refresh(&mut state);
        let presets = state.store.deck_presets().expect("presets");
        if let Some(other) = presets.iter().find(|preset| preset.id != 1) {
            select_preset(&mut state, other.id);
            assert_eq!(state.settings.preset_id, Some(other.id));
        }
    }
    #[test]
    fn a_second_preset_can_be_selected_from_the_segmented_control() {
        let (_dir, mut state) = seeded();
        let mut alternate = state
            .store
            .deck_presets()
            .expect("presets")
            .first()
            .cloned()
            .expect("default preset");
        alternate.id = 42;
        alternate.name = String::from("Alternate");
        state.store.write_preset(&alternate).expect("write preset");

        refresh(&mut state);
        let ids = state
            .settings
            .presets
            .iter()
            .map(|preset| preset.id)
            .collect::<Vec<_>>();
        assert_eq!(ids.len(), 2);
        let index = ids.iter().position(|id| *id == 42).expect("alternate");
        select_preset_at(&mut state, &ids, index);
        assert_eq!(state.settings.preset_id, Some(42));
    }
}
