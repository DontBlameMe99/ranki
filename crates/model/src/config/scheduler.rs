//! The `[scheduler]` table: FSRS weights, retention, and optimizer state.

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

use super::checked;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SchedulerConfig {
    #[serde(deserialize_with = "retention_field")]
    pub desired_retention: f32,
    #[serde(deserialize_with = "auto_optimize_field")]
    pub auto_optimize: bool,
    #[serde(deserialize_with = "params_field")]
    pub params: Vec<f32>,
    #[serde(deserialize_with = "decay_field")]
    pub decay: f32,
    #[serde(deserialize_with = "day_field")]
    pub last_optimized: u32,
    #[serde(deserialize_with = "reviews_field")]
    pub reviews_since: u32,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            desired_retention: 0.9,
            auto_optimize: true,
            params: Vec::new(),
            decay: 0.1542,
            last_optimized: 0,
            reviews_since: 0,
        }
    }
}

fn retention_field<'de, D>(deserializer: D) -> Result<f32, D::Error>
where
    D: Deserializer<'de>,
{
    checked(deserializer, "scheduler.desired_retention", 0.9, |value| {
        value.is_finite() && (0.7..=0.99).contains(value)
    })
}

fn auto_optimize_field<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    checked(deserializer, "scheduler.auto_optimize", true, |_| true)
}

fn params_field<'de, D>(deserializer: D) -> Result<Vec<f32>, D::Error>
where
    D: Deserializer<'de>,
{
    checked(deserializer, "scheduler.params", Vec::new(), |value| {
        matches!(value.len(), 0 | 17 | 19 | 21)
            && value.iter().all(|weight| weight.is_finite())
    })
}

fn decay_field<'de, D>(deserializer: D) -> Result<f32, D::Error>
where
    D: Deserializer<'de>,
{
    checked(deserializer, "scheduler.decay", 0.1542, |value| {
        value.is_finite() && (0.1..=0.8).contains(value)
    })
}

fn day_field<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    checked(deserializer, "scheduler.last_optimized", 0, |_| true)
}

fn reviews_field<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    checked(deserializer, "scheduler.reviews_since", 0, |_| true)
}
