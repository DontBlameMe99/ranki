//! The `[defaults]` table: the values a new collection starts with.

#![expect(
    clippy::unnecessary_wraps,
    reason = "serde field validators must return Result"
)]

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

use super::invalid;

/// Starting values for a collection Ranki creates.
///
/// The collection stores these itself: the rollover hour in collection config
/// and the limits on the deck presets. An existing collection keeps the values
/// it has, because they are the ones `AnkiWeb` and `.apkg` files carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DefaultsConfig {
    #[serde(deserialize_with = "rollover_field")]
    pub rollover: u8,
    #[serde(deserialize_with = "new_per_day_field")]
    pub new_per_day: u32,
    #[serde(deserialize_with = "reviews_per_day_field")]
    pub reviews_per_day: u32,
}

impl Default for DefaultsConfig {
    fn default() -> Self {
        Self {
            rollover: 4,
            new_per_day: 20,
            reviews_per_day: 200,
        }
    }
}

/// Largest daily limit the deck options editor accepts.
pub const MAX_LIMIT: u32 = 9999;

fn rollover_field<'de, D>(deserializer: D) -> Result<u8, D::Error>
where
    D: Deserializer<'de>,
{
    match u8::deserialize(deserializer) {
        Ok(value) if value <= 23 => Ok(value),
        _ => {
            invalid("defaults.rollover");
            Ok(4)
        }
    }
}

fn new_per_day_field<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    limit_field(deserializer, "defaults.new_per_day", 20)
}

fn reviews_per_day_field<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    limit_field(deserializer, "defaults.reviews_per_day", 200)
}

fn limit_field<'de, D>(
    deserializer: D,
    field: &str,
    default: u32,
) -> Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    match u32::deserialize(deserializer) {
        Ok(value) if value <= MAX_LIMIT => Ok(value),
        _ => {
            invalid(field);
            Ok(default)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DefaultsConfig;
    use crate::config::Config;
    use crate::config::parse;

    #[test]
    fn defaults_are_stable() {
        let defaults = DefaultsConfig::default();
        assert_eq!(defaults.rollover, 4);
        assert_eq!(defaults.new_per_day, 20);
        assert_eq!(defaults.reviews_per_day, 200);
        assert_eq!(parse("").defaults, defaults);
        assert_eq!(Config::default().defaults, defaults);
    }

    #[test]
    fn defaults_section_is_parsed_and_round_trips() {
        let config = parse(
            "[defaults]\nrollover = 9\nnew_per_day = 5\nreviews_per_day = 50\n",
        );
        assert_eq!(config.defaults.rollover, 9);
        assert_eq!(config.defaults.new_per_day, 5);
        assert_eq!(config.defaults.reviews_per_day, 50);
        let text = toml::to_string(&config).unwrap();
        assert_eq!(parse(&text), config);
    }

    #[test]
    fn out_of_range_values_fall_back_by_field() {
        let config = parse(
            "[defaults]\nrollover = 24\nnew_per_day = 10_000\n\
             reviews_per_day = 1\n",
        );
        assert_eq!(config.defaults.rollover, 4);
        assert_eq!(config.defaults.new_per_day, 20);
        assert_eq!(config.defaults.reviews_per_day, 1);

        let config = parse(
            "[defaults]\nrollover = -1\nnew_per_day = 'lots'\nreviews_per_day = -3\n",
        );
        assert_eq!(config.defaults, DefaultsConfig::default());
    }

    #[test]
    fn zero_turns_a_limit_off() {
        let config =
            parse("[defaults]\nnew_per_day = 0\nreviews_per_day = 0\n");
        assert_eq!(config.defaults.new_per_day, 0);
        assert_eq!(config.defaults.reviews_per_day, 0);
    }
}
