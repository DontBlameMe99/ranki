//! Deck records, their presets, and per-deck card counts.

use serde::{Deserialize, Serialize};

use crate::Id;

/// Learning and relearning step delays from an Anki deck preset, in seconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeckSteps {
    pub learning: Vec<u32>,
    pub relearning: Vec<u32>,
}

/// FSRS model settings from an Anki deck preset.
#[derive(Clone, Debug, PartialEq)]
pub struct DeckFsrsConfig {
    pub params: Vec<f32>,
    pub maximum_interval: i32,
}

impl Default for DeckSteps {
    fn default() -> Self {
        Self {
            learning: vec![60, 600],
            relearning: vec![600],
        }
    }
}

/// One day of the window Anki's load balancer spreads reviews across.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoadBalanceDay {
    /// Review cards of the same preset already due on this day.
    pub cards: u32,
    /// Day of the week, Monday is 0 and Sunday is 6.
    pub weekday: u8,
    /// Another card of the same note is due on this day.
    pub sibling: bool,
}

/// The review load a load balancer sees for one preset, starting today.
///
/// Anki reads 99 days so that avoiding siblings can weigh days outside the
/// fuzz window it schedules into.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadBalance {
    pub days: Vec<LoadBalanceDay>,
    /// Easy days percentages, Monday first, from the card's preset.
    pub easy_days: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deck {
    pub id: Id,
    pub name: String,
    pub description: String,
}

/// Card counts for every deck in a collection, in deck order.
pub type DeckTotals = Vec<(Id, DeckStats)>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeckStats {
    pub new_cards: usize,
    pub learning_cards: usize,
    pub review_cards: usize,
    pub total_cards: usize,
}
