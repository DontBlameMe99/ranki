use serde::{Deserialize, Serialize};

use crate::Id;
use crate::filtered::FilteredDeck;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnkiConfig {
    pub rollover: u8,
}

impl Default for AnkiConfig {
    fn default() -> Self {
        Self { rollover: 4 }
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
pub enum DeckKind {
    #[default]
    Normal,
    Filtered,
}

impl DeckKind {
    const TABLE: &[(Self, i32)] = &[(Self::Normal, 0), (Self::Filtered, 1)];

    #[must_use]
    pub fn code(self) -> i32 {
        crate::code_of(Self::TABLE, self, 0)
    }

    #[must_use]
    pub fn from_code(code: i32) -> Self {
        crate::enum_of(Self::TABLE, code, Self::Filtered)
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
pub enum LeechAction {
    Suspend,
    #[default]
    TagOnly,
}

impl LeechAction {
    const TABLE: &[(Self, u32)] = &[(Self::Suspend, 0), (Self::TagOnly, 1)];

    #[must_use]
    pub fn code(self) -> u32 {
        crate::code_of(Self::TABLE, self, 0)
    }

    #[must_use]
    pub fn from_code(code: u32) -> Self {
        crate::enum_of(Self::TABLE, code, Self::TagOnly)
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(default)]
pub struct DayLimit {
    pub limit: Option<u32>,
    pub today: u32,
    /// Day number from a schema-11 [day, amount] pair.
    pub day: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeckOverrides {
    pub new_limit: Option<u32>,
    pub review_limit: Option<u32>,
    pub desired_retention: Option<f32>,
    pub extend_new: u32,
    pub extend_review: u32,
    pub new_today: DayLimit,
    pub review_today: DayLimit,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Anki stores these independently toggled flags"
)]
#[serde(default)]
pub struct DeckCommon {
    pub study_collapsed: bool,
    pub browser_collapsed: bool,
    pub last_day_studied: u32,
    pub new_studied: i32,
    pub review_studied: i32,
    pub learning_studied: i32,
    pub milliseconds_studied: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EffectiveDeck {
    pub id: Id,
    pub name: String,
    pub description: String,
    pub kind: DeckKind,
    pub preset_id: Id,
    pub common: DeckCommon,
    pub overrides: DeckOverrides,
    pub markdown_description: bool,
    /// Exact schema-11 entry, kept so unknown keys survive writes.
    pub raw_json: Option<String>,
    #[serde(default)]
    pub unknown_common_fields: Vec<u8>,
    #[serde(default)]
    pub unknown_normal_fields: Vec<u8>,
    #[serde(default)]
    pub unknown_kind_fields: Vec<u8>,
    pub raw_common: Vec<u8>,
    /// Unknown fields in a filtered deck's kind message.
    pub raw_kind: Option<Vec<u8>>,
    pub filtered: Option<FilteredDeck>,
}

impl EffectiveDeck {
    #[must_use]
    pub fn desired_retention(&self, preset: &DeckPreset) -> f32 {
        self.overrides
            .desired_retention
            .unwrap_or(preset.desired_retention)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "these flags mirror independently stored Anki options"
)]
pub struct DeckPreset {
    pub id: Id,
    pub name: String,
    pub mtime_secs: i64,
    pub usn: i32,
    pub learning_steps: Vec<f32>,
    pub relearning_steps: Vec<f32>,
    pub graduating_interval_good: u32,
    pub graduating_interval_easy: u32,
    pub initial_ease: f32,
    pub hard_multiplier: f32,
    pub easy_multiplier: f32,
    pub interval_multiplier: f32,
    pub lapse_multiplier: f32,
    pub maximum_interval: u32,
    pub minimum_lapse_interval: u32,
    pub new_per_day: u32,
    pub reviews_per_day: u32,
    pub new_per_day_minimum: u32,
    pub bury_new: bool,
    pub bury_reviews: bool,
    pub bury_interday_learning: bool,
    pub leech_action: LeechAction,
    pub leech_threshold: u32,
    pub new_card_insert_order: u32,
    pub new_card_gather_priority: u32,
    pub new_card_sort_order: u32,
    pub new_mix: u32,
    pub interday_learning_mix: u32,
    pub review_order: u32,
    pub fsrs_params_4: Vec<f32>,
    pub fsrs_params_5: Vec<f32>,
    pub fsrs_params_6: Vec<f32>,
    pub desired_retention: f32,
    pub historical_retention: f32,
    pub easy_days_percentages: Vec<f32>,
    pub param_search: String,
    pub ignore_revlogs_before_date: String,
    pub max_taken_secs: u32,
    pub disable_autoplay: bool,
    pub show_timer: bool,
    pub stop_timer_on_answer: bool,
    pub seconds_to_show_question: f32,
    pub seconds_to_show_answer: f32,
    pub question_action: u32,
    pub answer_action: u32,
    pub wait_for_audio: bool,
    pub skip_question_when_replaying_answer: bool,
    /// Exact schema-11 entry, kept so unknown keys survive writes.
    pub raw_json: Option<String>,
    /// Unknown protobuf config.other bytes.
    pub raw: Vec<u8>,
    /// Unknown fields other than 255, kept verbatim across rewrites.
    pub unknown_fields: Vec<u8>,
}

impl DeckPreset {
    #[must_use]
    pub fn fsrs_params(&self) -> &[f32] {
        if !self.fsrs_params_6.is_empty() {
            &self.fsrs_params_6
        } else if !self.fsrs_params_5.is_empty() {
            &self.fsrs_params_5
        } else {
            &self.fsrs_params_4
        }
    }
}

impl Default for DeckPreset {
    fn default() -> Self {
        Self {
            id: 1,
            name: "Default".into(),
            mtime_secs: 0,
            usn: 0,
            learning_steps: vec![1.0, 10.0],
            relearning_steps: vec![10.0],
            graduating_interval_good: 1,
            graduating_interval_easy: 4,
            initial_ease: 2.5,
            hard_multiplier: 1.2,
            easy_multiplier: 1.3,
            interval_multiplier: 1.0,
            lapse_multiplier: 0.0,
            maximum_interval: 36_500,
            minimum_lapse_interval: 1,
            new_per_day: 20,
            reviews_per_day: 200,
            new_per_day_minimum: 0,
            bury_new: false,
            bury_reviews: false,
            bury_interday_learning: false,
            leech_action: LeechAction::TagOnly,
            leech_threshold: 8,
            new_card_insert_order: 0,
            new_card_gather_priority: 0,
            new_card_sort_order: 0,
            new_mix: 0,
            interday_learning_mix: 0,
            review_order: 0,
            fsrs_params_4: Vec::new(),
            fsrs_params_5: Vec::new(),
            fsrs_params_6: Vec::new(),
            desired_retention: 0.9,
            historical_retention: 0.9,
            easy_days_percentages: vec![1.0; 7],
            param_search: String::new(),
            ignore_revlogs_before_date: String::new(),
            max_taken_secs: 60,
            disable_autoplay: false,
            show_timer: false,
            stop_timer_on_answer: false,
            seconds_to_show_question: 0.0,
            seconds_to_show_answer: 0.0,
            question_action: 0,
            answer_action: 0,
            wait_for_audio: true,
            skip_question_when_replaying_answer: false,
            raw_json: None,
            raw: Vec::new(),
            unknown_fields: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeckSettings {
    pub new_per_day: u32,
    pub reviews_per_day: u32,
    pub learning_steps: Vec<f32>,
    pub relearning_steps: Vec<f32>,
    pub desired_retention: f32,
}

impl Default for DeckSettings {
    fn default() -> Self {
        let preset = DeckPreset::default();
        Self {
            new_per_day: preset.new_per_day,
            reviews_per_day: preset.reviews_per_day,
            learning_steps: preset.learning_steps,
            relearning_steps: preset.relearning_steps,
            desired_retention: preset.desired_retention,
        }
    }
}

pub const MAX_STEP_MINUTES: f32 = 2_147_483_648.0 / 60.0;

#[must_use]
pub fn parse_steps(input: &str) -> Vec<f32> {
    input
        .split_whitespace()
        .filter_map(|word| {
            let digits = word.chars().take_while(char::is_ascii_digit).count();
            if digits == 0 {
                return None;
            }
            let amount = word.get(..digits)?.parse::<f32>().ok()?;
            let seconds = match word.get(digits..)?.chars().next() {
                Some('s') => amount,
                Some('h') => amount * 3_600.,
                Some('d') => amount * 86_400.,
                _ => amount * 60.,
            };
            let capped = seconds.min(2_147_483_648.);
            (capped > 0.).then_some(capped / 60.)
        })
        .collect()
}

#[must_use]
pub fn format_steps(steps: &[f32]) -> String {
    steps
        .iter()
        .map(|minutes| {
            let seconds = (minutes * 60.).round();
            if seconds >= 86_400. && seconds % 86_400. == 0. {
                format!("{:.0}d", seconds / 86_400.)
            } else if seconds >= 3_600. && seconds % 3_600. == 0. {
                format!("{:.0}h", seconds / 3_600.)
            } else if seconds >= 60. && seconds % 60. == 0. {
                format!("{:.0}m", seconds / 60.)
            } else {
                format!("{seconds:.0}s")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::{format_steps, parse_steps};

    #[test]
    fn steps_round_trip_anki_units() {
        assert_eq!(parse_steps("1m 10m"), [1., 10.]);
        assert_eq!(parse_steps("30s 1h 2d"), [0.5, 60., 2_880.]);
        assert_eq!(parse_steps("0 1x 10"), [1., 10.]);
        assert_eq!(format_steps(&[1., 10.]), "1m 10m");
        assert_eq!(format_steps(&[0.5, 60., 2_880.]), "30s 1h 2d");
        assert_eq!(format_steps(&[90., 1.5]), "90m 90s");
    }
}
