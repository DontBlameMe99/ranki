use serde::{Deserialize, Serialize};

use crate::Id;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeckSteps {
    pub learning: Vec<u32>,
    pub relearning: Vec<u32>,
}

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoadBalanceDay {
    pub cards: u32,
    /// Monday is 0, Sunday is 6.
    pub weekday: u8,
    pub sibling: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadBalance {
    pub days: Vec<LoadBalanceDay>,
    /// Monday first.
    pub easy_days: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deck {
    pub id: Id,
    pub name: String,
    pub description: String,
}

pub type DeckTotals = Vec<(Id, DeckStats)>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeckStats {
    pub new_cards: usize,
    pub learning_cards: usize,
    pub review_cards: usize,
    pub total_cards: usize,
}
