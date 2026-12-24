use std::sync::{Arc, Mutex, PoisonError};

use ranki_core::Store;
use ranki_model::{DeckPreset, LeechAction, StoreError};
use rune_kit::NumberFieldState;

use crate::app::{State as AppState, ToastKind};
use crate::browse::{Outcome, queue_write};

pub const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
pub const EASY_AMOUNTS: [f32; 3] = [0.0, 0.5, 1.0];

pub(super) const MAX_LEECH_THRESHOLD: u32 = 9999;

type ExportReport = Result<String, String>;

#[derive(Default)]
pub struct Job {
    running: bool,
    result: Arc<Mutex<Option<ExportReport>>>,
}

impl Job {
    #[must_use]
    pub const fn is_running(&self) -> bool {
        self.running
    }

    pub fn begin(&mut self) -> Arc<Mutex<Option<ExportReport>>> {
        self.running = true;
        Arc::clone(&self.result)
    }

    pub const fn abandon(&mut self) {
        self.running = false;
    }

    pub fn take_finished(&mut self) -> Option<ExportReport> {
        let finished = self
            .result
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()?;
        self.running = false;
        Some(finished)
    }
}

pub struct State {
    pub loaded: bool,
    pub leech_threshold: u32,
    pub leech_action: LeechAction,
    pub easy_days_percentages: Vec<f32>,
    pub rollover: u8,
    pub export: Job,
    pub threshold: NumberFieldState,
    pub rollover_hour: NumberFieldState,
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
            rollover: 0,
            export: Job::default(),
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

fn easy_days(preset: &DeckPreset) -> Vec<f32> {
    if preset.easy_days_percentages.is_empty() {
        vec![1.0; DAYS.len()]
    } else {
        preset.easy_days_percentages.clone()
    }
}
pub fn refresh(state: &mut AppState) {
    state.ui_settings_study_refresh();
}

fn write_global_preset_values(
    state: &mut AppState,
    change: impl Fn(&mut DeckPreset) + Send + 'static,
) {
    queue_write(state, move |store| match write_presets(store, &change) {
        Ok(()) => Outcome {
            ..Outcome::default()
        },
        Err(error) => Outcome::failed(error, "save study options"),
    });
}

fn write_presets(
    store: &mut dyn Store,
    change: &impl Fn(&mut DeckPreset),
) -> Result<(), StoreError> {
    for mut preset in store.deck_presets()? {
        change(&mut preset);
        store.write_preset(&preset)?;
    }
    Ok(())
}
pub fn set_leech_enabled(state: &mut AppState, enabled: bool) {
    if state.options.study.leech_enabled == enabled {
        return;
    }
    state.options.study.leech_enabled = enabled;
    state.save_toast("Could not save study options");
}

pub fn set_leech_threshold(state: &mut AppState, threshold: u32) {
    let bounded = threshold.clamp(1, MAX_LEECH_THRESHOLD);
    if bounded == state.settings.leech_threshold {
        return;
    }
    state.settings.leech_threshold = bounded;
    write_global_preset_values(state, move |preset| {
        preset.leech_threshold = bounded;
    });
}

pub fn set_leech_action(state: &mut AppState, action: LeechAction) {
    if action == state.settings.leech_action {
        return;
    }
    state.settings.leech_action = action;
    write_global_preset_values(state, move |preset| {
        preset.leech_action = action;
    });
}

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
    state.settings.easy_days_percentages = percentages;
    write_global_preset_values(state, move |preset| {
        preset.easy_days_percentages.clone_from(&stored);
    });
}

pub fn set_easy_amount(state: &mut AppState, day: usize, index: usize) {
    let Some(amount) = EASY_AMOUNTS.get(index).copied() else {
        return;
    };
    set_easy_day(state, day, amount);
}

pub fn set_rollover(state: &mut AppState, hour: u8) {
    let bounded_hour = hour.min(23);
    if bounded_hour == state.settings.rollover {
        return;
    }
    state.settings.rollover = bounded_hour;
    queue_write(state, move |store| match store.set_rollover(bounded_hour) {
        Ok(()) => Outcome {
            ..Outcome::default()
        },
        Err(error) => Outcome::failed(error, "save rollover hour"),
    });
}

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

impl AppState {
    pub fn ui_settings_study_refresh(&mut self) {
        match self.store.deck_presets() {
            Ok(presets) => self.apply_presets(&presets),
            Err(error) => {
                self.toast(
                    ToastKind::Error,
                    format!("Could not load study options: {error}"),
                );
            }
        }
        match self.store.anki_config() {
            Ok(config) => self.settings.rollover = config.rollover.min(23),
            Err(error) => {
                self.toast(
                    ToastKind::Error,
                    format!("Could not load rollover hour: {error}"),
                );
            }
        }
        self.settings
            .threshold
            .set_value(Some(f64::from(self.settings.leech_threshold)));
        self.settings
            .rollover_hour
            .set_value(Some(f64::from(self.settings.rollover)));
        self.settings
            .backup_keep
            .set_value(Some(f64::from(self.options.backup.keep)));
        self.settings.loaded = true;
    }
    fn apply_presets(&mut self, presets: &[DeckPreset]) {
        let source = presets
            .iter()
            .find(|preset| preset.id == 1)
            .or_else(|| presets.first());
        if let Some(preset) = source {
            self.settings.leech_threshold = preset.leech_threshold;
            self.settings.leech_action = preset.leech_action;
            self.settings.easy_days_percentages = easy_days(preset);
        }
    }
}
