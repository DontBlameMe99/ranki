//! Study settings: global study values, rollover, and review shortcuts.

use std::array;

use ranki_model::{DeckPreset, LeechAction, Rating, StudyConfig};
use rune::TextEdit;
use rune_kit::NumberFieldState;

use crate::app::{
    self, EXTERNAL_CHANGE_MESSAGE, State as AppState, ToastKind, is_single_key,
};

/// One editable shortcut on the answer keys card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    Rating(Rating),
    Suspend,
    Bury,
}

impl Shortcut {
    /// Its slot in the key fields, in display order.
    #[must_use]
    pub const fn slot(self) -> usize {
        match self {
            Self::Rating(Rating::Again) => 0,
            Self::Rating(Rating::Hard) => 1,
            Self::Rating(Rating::Good) => 2,
            Self::Rating(Rating::Easy) => 3,
            Self::Suspend => 4,
            Self::Bury => 5,
        }
    }

    /// The row label above its field.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rating(Rating::Again) => "Again",
            Self::Rating(Rating::Hard) => "Hard",
            Self::Rating(Rating::Good) => "Good",
            Self::Rating(Rating::Easy) => "Easy",
            Self::Suspend => "Suspend",
            Self::Bury => "Bury",
        }
    }

    /// What the shortcut's tooltip says it does.
    #[must_use]
    pub const fn help(self) -> &'static str {
        match self {
            Self::Rating(Rating::Again) => "The key that answers Again.",
            Self::Rating(Rating::Hard) => "The key that answers Hard.",
            Self::Rating(Rating::Good) => "The key that answers Good.",
            Self::Rating(Rating::Easy) => "The key that answers Easy.",
            Self::Suspend => {
                "The key that suspends the card: it stays out of reviews until you unsuspend it."
            }
            Self::Bury => "The key that buries the card until tomorrow.",
        }
    }
}

/// Every shortcut the answer keys card edits, in display order.
pub const SHORTCUTS: [Shortcut; 6] = [
    Shortcut::Rating(Rating::Again),
    Shortcut::Rating(Rating::Hard),
    Shortcut::Rating(Rating::Good),
    Shortcut::Rating(Rating::Easy),
    Shortcut::Suspend,
    Shortcut::Bury,
];

pub const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
pub const EASY_AMOUNTS: [f32; 3] = [0.0, 0.5, 1.0];

const MAX_KEY_CHARS: usize = 24;
pub(super) const MAX_LEECH_THRESHOLD: u32 = 9999;

/// Cached values for the study panel. Refreshed when the screen opens.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the panel caches independently stored on/off settings"
)]
pub struct State {
    pub loaded: bool,
    pub leech_threshold: u32,
    pub leech_action: LeechAction,
    pub easy_days_percentages: Vec<f32>,
    pub load_balancer_enabled: bool,
    pub rollover: u8,
    pub key_fields: [TextEdit; 6],
    pub export: super::export::Job,
    /// The leech threshold field, mirroring `leech_threshold`.
    pub threshold: NumberFieldState,
    /// The rollover hour field, mirroring `rollover`.
    pub rollover_hour: NumberFieldState,
    /// The backup retention field, mirroring `options.backup.keep`.
    pub backup_keep: NumberFieldState,
}

impl Default for State {
    fn default() -> Self {
        let preset = DeckPreset::default();
        Self {
            loaded: false,
            leech_threshold: preset.leech_threshold,
            leech_action: preset.leech_action,
            easy_days_percentages: preset.easy_days_percentages,
            load_balancer_enabled: preset.load_balancer_enabled,
            rollover: 0,
            key_fields: array::from_fn(|_| TextEdit::new(String::new())),
            export: super::export::Job::default(),
            threshold: NumberFieldState::new(Some(f64::from(
                preset.leech_threshold,
            ))),
            rollover_hour: NumberFieldState::new(Some(0.0)),
            backup_keep: NumberFieldState::new(Some(f64::from(
                crate::Options::default().backup.keep,
            ))),
        }
    }
}

/// The key saved for one shortcut.
#[must_use]
fn saved_key(study: &StudyConfig, shortcut: Shortcut) -> String {
    match shortcut {
        Shortcut::Rating(rating) => study.answer_key(rating),
        Shortcut::Suspend => &study.suspend,
        Shortcut::Bury => &study.bury,
    }
    .to_owned()
}

fn save_key(study: &mut StudyConfig, shortcut: Shortcut, key: String) {
    match shortcut {
        Shortcut::Rating(rating) => study.set_answer_key(rating, key),
        Shortcut::Suspend => study.suspend = key,
        Shortcut::Bury => study.bury = key,
    }
}

/// The key field for one shortcut.
#[must_use]
#[expect(
    clippy::indexing_slicing,
    reason = "shortcut slots are the six fixed key fields"
)]
pub const fn key_field(state: &AppState, slot: usize) -> &TextEdit {
    &state.settings.key_fields[slot]
}

/// Mutable key field for one shortcut.
#[expect(
    clippy::indexing_slicing,
    reason = "shortcut slots are the six fixed key fields"
)]
pub const fn key_field_mut(state: &mut AppState, slot: usize) -> &mut TextEdit {
    &mut state.settings.key_fields[slot]
}

fn easy_days(preset: &DeckPreset) -> Vec<f32> {
    if preset.easy_days_percentages.is_empty() {
        vec![1.0; DAYS.len()]
    } else {
        preset.easy_days_percentages.clone()
    }
}
/// Reads global study values, rollover hour, and answer keys when the screen
/// opens.
pub fn refresh(state: &mut AppState) {
    match state.store.deck_presets() {
        Ok(presets) => {
            let source = presets
                .iter()
                .find(|preset| preset.id == 1)
                .or_else(|| presets.first());
            if let Some(preset) = source {
                state.settings.leech_threshold = preset.leech_threshold;
                state.settings.leech_action = preset.leech_action;
                state.settings.easy_days_percentages = easy_days(preset);
            }
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not load study options: {error}"),
            );
        }
    }
    match state.store.load_balancer_enabled() {
        Ok(enabled) => state.settings.load_balancer_enabled = enabled,
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not load the load balancer: {error}"),
            );
        }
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
    for shortcut in SHORTCUTS {
        let key = saved_key(&state.options.study, shortcut);
        *key_field_mut(state, shortcut.slot()) = TextEdit::new(key);
    }
    state
        .settings
        .threshold
        .set_value(Some(f64::from(state.settings.leech_threshold)));
    state
        .settings
        .rollover_hour
        .set_value(Some(f64::from(state.settings.rollover)));
    state
        .settings
        .backup_keep
        .set_value(Some(f64::from(state.options.backup.keep)));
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
    if let Err(error) = state.save_now() {
        state.toast(
            ToastKind::Error,
            format!("Could not save study options: {error}"),
        );
    }
}

fn write_global_preset_values(
    state: &mut AppState,
    change: impl Fn(&mut DeckPreset),
) -> bool {
    if stale(state) {
        return false;
    }
    let presets = match state.store.deck_presets() {
        Ok(presets) => presets,
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not save study options: {error}"),
            );
            return false;
        }
    };
    for mut preset in presets {
        change(&mut preset);
        if let Err(error) = state.store.write_preset(&preset) {
            state.toast(
                ToastKind::Error,
                format!("Could not save study options: {error}"),
            );
            return false;
        }
    }
    app::note_collection_change(state);
    true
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
    let bounded = threshold.clamp(1, MAX_LEECH_THRESHOLD);
    if bounded == state.settings.leech_threshold {
        return;
    }
    if write_global_preset_values(state, |preset| {
        preset.leech_threshold = bounded;
    }) {
        state.settings.leech_threshold = bounded;
    }
}

/// Chooses tagging or suspending when a card becomes a leech.
pub fn set_leech_action(state: &mut AppState, action: LeechAction) {
    if action == state.settings.leech_action {
        return;
    }
    if write_global_preset_values(state, |preset| {
        preset.leech_action = action;
    }) {
        state.settings.leech_action = action;
    }
}

/// Sets one weekday's easy-day percentage, from 0 to 7 for Mon to Sun.
pub fn set_easy_day(state: &mut AppState, day: usize, value: f32) {
    if day >= DAYS.len() {
        return;
    }
    let mut percentages = state.settings.easy_days_percentages.clone();
    if percentages.len() < DAYS.len() {
        percentages.resize(DAYS.len(), 1.0);
    }
    let bounded = value.clamp(0.0, 1.0);
    let Some(percent) = percentages.get_mut(day) else {
        return;
    };
    if (*percent - bounded).abs() < f32::EPSILON {
        return;
    }
    *percent = bounded;
    let stored = percentages.clone();
    if write_global_preset_values(state, move |preset| {
        preset.easy_days_percentages.clone_from(&stored);
    }) {
        state.settings.easy_days_percentages = percentages;
    }
}

/// Sets an easy-day value by its position in the segmented control.
pub fn set_easy_amount(state: &mut AppState, day: usize, index: usize) {
    let Some(amount) = EASY_AMOUNTS.get(index).copied() else {
        return;
    };
    set_easy_day(state, day, amount);
}

/// Turns spreading reviews across nearby days on or off.
pub fn set_load_balancing(state: &mut AppState, enabled: bool) {
    if enabled == state.settings.load_balancer_enabled || stale(state) {
        return;
    }
    match state.store.set_load_balancer_enabled(enabled) {
        Ok(()) => {
            state.settings.load_balancer_enabled = enabled;
            app::note_collection_change(state);
        }
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not save the load balancer: {error}"),
            );
        }
    }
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

/// Saves one shortcut while its field is being edited.
pub fn set_shortcut(state: &mut AppState, shortcut: Shortcut, key: &str) {
    let trimmed = key.trim();
    if !usable_key(trimmed) {
        return;
    }
    let wanted = trimmed.to_owned();
    let slot = shortcut.slot();
    let previous = saved_key(&state.options.study, shortcut);
    let taken = !wanted.is_empty()
        && SHORTCUTS.iter().any(|other| {
            *other != shortcut
                && saved_key(&state.options.study, *other)
                    .trim()
                    .eq_ignore_ascii_case(&wanted)
        });
    if taken {
        state.toast(
            ToastKind::Error,
            "That key is already used by another shortcut",
        );
        *key_field_mut(state, slot) = TextEdit::new(previous);
        return;
    }
    if wanted == previous {
        return;
    }
    save_key(&mut state.options.study, shortcut, wanted);
    persist_options(state);
}

/// Rejects a draft shortcut when its field is committed.
pub fn commit_shortcut(state: &mut AppState, shortcut: Shortcut, key: &str) {
    let trimmed = key.trim();
    if usable_key(trimmed) {
        return;
    }
    let slot = shortcut.slot();
    let previous = saved_key(&state.options.study, shortcut);
    state.toast(ToastKind::Error, "Use one key, with optional modifiers.");
    *key_field_mut(state, slot) = TextEdit::new(previous);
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
        Shortcut, commit_shortcut, refresh, set_easy_day, set_leech_action,
        set_leech_enabled, set_leech_threshold, set_load_balancing,
        set_rollover, set_shortcut,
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
            shared_update: None,
        });
        (dir, state)
    }

    #[test]
    fn opening_the_screen_loads_study_values_and_shortcuts() {
        let (_dir, mut state) = seeded();
        refresh(&mut state);
        assert!(state.settings.loaded);
        assert_eq!(state.settings.key_fields[0].text, "1");
        assert_eq!(state.settings.key_fields[3].text, "4");
        assert_eq!(state.settings.key_fields[4].text, "@");
        assert_eq!(state.settings.key_fields[5].text, "-");
    }

    #[test]
    fn the_load_balancer_switch_reaches_the_collection() {
        let (_dir, mut state) = seeded();
        refresh(&mut state);
        assert!(state.settings.load_balancer_enabled);

        set_load_balancing(&mut state, false);
        assert!(!state.settings.load_balancer_enabled);
        assert!(!state.store.load_balancer_enabled().expect("flag"));

        state.stale_external = true;
        set_load_balancing(&mut state, true);
        assert!(!state.store.load_balancer_enabled().expect("flag"));
        assert!(!state.settings.load_balancer_enabled);

        state.stale_external = false;
        refresh(&mut state);
        set_load_balancing(&mut state, true);
        assert!(state.store.load_balancer_enabled().expect("flag"));
    }

    #[test]
    fn a_stale_collection_keeps_the_cached_study_values() {
        let (_dir, mut state) = seeded();
        refresh(&mut state);
        let threshold = state.settings.leech_threshold;
        let easy_days = state.settings.easy_days_percentages.clone();
        state.stale_external = true;

        set_leech_threshold(&mut state, 12);
        set_leech_action(&mut state, LeechAction::Suspend);
        set_easy_day(&mut state, 0, 0.0);

        assert_eq!(state.settings.leech_threshold, threshold);
        assert_eq!(state.settings.leech_action, LeechAction::TagOnly);
        assert_eq!(state.settings.easy_days_percentages, easy_days);
        let preset = state
            .store
            .deck_presets()
            .expect("presets")
            .into_iter()
            .next()
            .expect("default preset");
        assert_eq!(preset.leech_threshold, threshold);
        assert_eq!(preset.leech_action, LeechAction::TagOnly);
        assert_eq!(preset.easy_days_percentages, easy_days);
    }

    #[test]
    fn study_changes_reach_the_store_and_the_settings_saver() {
        let (_dir, mut state) = seeded();
        refresh(&mut state);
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
        set_leech_enabled(&mut state, false);
        assert!(!state.options.study.leech_enabled);
        set_leech_threshold(&mut state, 12);
        set_leech_action(&mut state, LeechAction::Suspend);
        set_easy_day(&mut state, 0, 0.0);
        set_easy_day(&mut state, 6, 0.5);

        let presets = state.store.deck_presets().expect("presets");
        assert_eq!(presets.len(), 2);
        for preset in presets {
            assert_eq!(preset.leech_threshold, 12);
            assert_eq!(preset.leech_action, LeechAction::Suspend);
            assert_eq!(preset.easy_days_percentages[0], 0.0);
            assert_eq!(preset.easy_days_percentages[6], 0.5);
        }

        set_rollover(&mut state, 6);
        assert_eq!(state.store.anki_config().expect("config").rollover, 6);
        assert_eq!(state.settings.rollover, 6);

        set_shortcut(&mut state, Shortcut::Rating(Rating::Again), "q");
        assert_eq!(state.options.study.answer_key(Rating::Again), "q");
        set_shortcut(&mut state, Shortcut::Rating(Rating::Hard), "Q");
        assert_eq!(state.options.study.answer_key(Rating::Hard), "2");
        assert!(state.toasts.iter().any(|toast| toast.text
            == "That key is already used by another shortcut"));
        set_shortcut(&mut state, Shortcut::Suspend, "!");
        assert_eq!(state.options.study.suspend, "!");
        set_shortcut(&mut state, Shortcut::Bury, "q");
        assert_eq!(state.options.study.bury, "-", "an answer key holds q");
        set_shortcut(&mut state, Shortcut::Bury, "b");
        assert_eq!(state.options.study.bury, "b");
    }

    #[test]
    fn a_shortcut_must_be_one_key() {
        let (_dir, mut state) = seeded();
        refresh(&mut state);

        state.settings.key_fields[0] = TextEdit::new("1a");
        set_shortcut(&mut state, Shortcut::Rating(Rating::Again), "1a");
        assert_eq!(state.options.study.answer_key(Rating::Again), "1");
        assert_eq!(state.settings.key_fields[0].text, "1a");
        assert!(state.toasts.is_empty());

        commit_shortcut(&mut state, Shortcut::Rating(Rating::Again), "1a");
        assert_eq!(state.settings.key_fields[0].text, "1");
        assert!(state.toasts.iter().any(|toast| {
            toast.text == "Use one key, with optional modifiers."
        }));

        let long = "control+shift+option+pageup";
        state.settings.key_fields[0] = TextEdit::new(long);
        set_shortcut(&mut state, Shortcut::Rating(Rating::Again), long);
        assert_eq!(state.options.study.answer_key(Rating::Again), "1");
        commit_shortcut(&mut state, Shortcut::Rating(Rating::Again), long);
        assert_eq!(state.settings.key_fields[0].text, "1");

        set_shortcut(
            &mut state,
            Shortcut::Rating(Rating::Again),
            "ctrl+shift+a",
        );
        assert_eq!(
            state.options.study.answer_key(Rating::Again),
            "ctrl+shift+a"
        );
        set_shortcut(&mut state, Shortcut::Rating(Rating::Again), "esc");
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
            state.settings.key_fields[0] = TextEdit::new(key);
            set_shortcut(&mut state, Shortcut::Rating(Rating::Again), key);
            assert_eq!(state.settings.key_fields[0].text, key);
        }
        assert_eq!(
            state.options.study.answer_key(Rating::Again),
            "ctrl+shift+a"
        );

        commit_shortcut(
            &mut state,
            Shortcut::Rating(Rating::Again),
            "ctrl+shift+a",
        );
        assert_eq!(state.settings.key_fields[0].text, "ctrl+shift+a");
        assert!(state.toasts.is_empty());
    }
}
