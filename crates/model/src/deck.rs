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
