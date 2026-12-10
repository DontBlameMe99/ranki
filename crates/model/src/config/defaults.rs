//! The `[defaults]` table: the values a new collection starts with.

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;

use super::checked;
use super::checked_field;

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

checked_field!(rollover_field, u8, "defaults.rollover", 4, |value| *value
    <= 23);
checked_field!(
    new_per_day_field,
    u32,
    "defaults.new_per_day",
    20,
    |value| *value <= MAX_LIMIT
);
checked_field!(
    reviews_per_day_field,
    u32,
    "defaults.reviews_per_day",
    200,
    |value| *value <= MAX_LIMIT
);
