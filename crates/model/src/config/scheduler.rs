//! The `[scheduler]` table: FSRS weights, retention, and optimizer state.

#![expect(
    clippy::unnecessary_wraps,
    reason = "serde field validators must return Result"
)]

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

use super::invalid;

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
    match f32::deserialize(deserializer) {
        Ok(value) if value.is_finite() && (0.7..=0.99).contains(&value) => {
            Ok(value)
        }
        _ => {
            invalid("scheduler.desired_retention");
            Ok(0.9)
        }
    }
}

fn auto_optimize_field<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    bool::deserialize(deserializer).map_or_else(
        |_| {
            invalid("scheduler.auto_optimize");
            Ok(true)
        },
        Ok,
    )
}

fn params_field<'de, D>(deserializer: D) -> Result<Vec<f32>, D::Error>
where
    D: Deserializer<'de>,
{
    match Vec::<f32>::deserialize(deserializer) {
        Ok(value)
            if matches!(value.len(), 0 | 17 | 19 | 21)
                && value.iter().all(|weight| weight.is_finite()) =>
        {
            Ok(value)
        }
        _ => {
            invalid("scheduler.params");
            Ok(Vec::new())
        }
    }
}

fn decay_field<'de, D>(deserializer: D) -> Result<f32, D::Error>
where
    D: Deserializer<'de>,
{
    match f32::deserialize(deserializer) {
        Ok(value) if value.is_finite() && (0.1..=0.8).contains(&value) => {
            Ok(value)
        }
        _ => {
            invalid("scheduler.decay");
            Ok(0.1542)
        }
    }
}

fn day_field<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    u32::deserialize(deserializer).map_or_else(
        |_| {
            invalid("scheduler.last_optimized");
            Ok(0)
        },
        Ok,
    )
}

fn reviews_field<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    u32::deserialize(deserializer).map_or_else(
        |_| {
            invalid("scheduler.reviews_since");
            Ok(0)
        },
        Ok,
    )
}

#[cfg(test)]
mod tests {
    use crate::config::parse;

    #[test]
    fn retention_outside_the_anki_range_falls_back() {
        let config = parse("[scheduler]\ndesired_retention = 0.6\n");
        assert_eq!(config.scheduler.desired_retention, 0.9);
        let config = parse("[scheduler]\ndesired_retention = 0.8\n");
        assert_eq!(config.scheduler.desired_retention, 0.8);
    }

    #[test]
    fn scheduler_optimization_config_round_trips() {
        let config = parse(
            "[scheduler]\nauto_optimize = false\n\
             params = [0.2, 1.3, 2.3, 8.2, 6.4, 0.8, 3.0, 0.0, 1.8, 0.1, \
             0.7, 1.4, 0.0, 0.2, 1.6, 0.6, 1.8, 0.5, 0.0, 0.0, 0.15]\n\
             decay = 0.2\nlast_optimized = 19_800\nreviews_since = 42\n",
        );
        assert!(!config.scheduler.auto_optimize);
        assert_eq!(config.scheduler.params.len(), 21);
        assert_eq!(config.scheduler.decay, 0.2);
        assert_eq!(config.scheduler.last_optimized, 19_800);
        assert_eq!(config.scheduler.reviews_since, 42);
        let text = toml::to_string(&config).unwrap();
        assert_eq!(parse(&text), config);
    }

    #[test]
    fn invalid_optimization_fields_fall_back() {
        let config = parse(
            "[scheduler]\nparams = [1.0, 2.0]\ndecay = 3.0\n\
             last_optimized = -1\nreviews_since = -2\nauto_optimize = 'no'\n",
        );
        assert_eq!(config.scheduler, super::SchedulerConfig::default());
    }
}
