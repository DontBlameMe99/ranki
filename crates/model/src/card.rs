use serde::{Deserialize, Serialize};

use crate::Id;
use crate::Note;

pub type CardWithNote = (Card, Note);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CardType {
    New,
    Learning,
    Review,
    Relearning,
}

impl CardType {
    const TABLE: &[(Self, i64)] = &[
        (Self::New, 0),
        (Self::Learning, 1),
        (Self::Review, 2),
        (Self::Relearning, 3),
    ];

    #[must_use]
    pub fn code(self) -> i64 {
        crate::code_of(Self::TABLE, self, 0)
    }

    #[must_use]
    pub fn from_code(code: i64) -> Self {
        crate::enum_of(Self::TABLE, code, Self::New)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CardQueue {
    New,
    Learning,
    Review,
    DayLearning,
    Suspended,
    Buried,
    ManuallyBuried,
    Preview,
}

impl CardQueue {
    const TABLE: &[(Self, i64)] = &[
        (Self::New, 0),
        (Self::Learning, 1),
        (Self::Review, 2),
        (Self::DayLearning, 3),
        (Self::Suspended, -1),
        (Self::Buried, -2),
        (Self::ManuallyBuried, -3),
        (Self::Preview, 4),
    ];

    #[must_use]
    pub fn code(self) -> i64 {
        crate::code_of(Self::TABLE, self, -1)
    }

    #[must_use]
    pub fn from_code(code: i64) -> Self {
        crate::enum_of(Self::TABLE, code, Self::Suspended)
    }

    #[must_use]
    pub const fn is_due(self) -> bool {
        matches!(
            self,
            Self::New
                | Self::Learning
                | Self::Review
                | Self::DayLearning
                | Self::Preview
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub id: Id,
    pub note_id: Id,
    pub deck_id: Id,
    pub ordinal: u16,
    /// Seconds since the epoch.
    pub modified: i64,
    pub usn: i32,
    pub card_type: CardType,
    pub queue: CardQueue,
    /// New cards: position. Learning cards: Unix seconds. Review cards: day number.
    pub due: i64,
    pub interval: i32,
    pub factor: u32,
    pub reps: u32,
    pub lapses: u32,
    pub left: u32,
    pub original_due: i64,
    pub original_deck_id: Id,
    pub flags: i32,
    pub data: String,
}

impl Card {
    #[must_use]
    pub const fn home_deck_id(&self) -> Id {
        if self.original_deck_id == 0 {
            self.deck_id
        } else {
            self.original_deck_id
        }
    }
    pub fn move_out_of_filtered_deck(&mut self, deck_id: Id) {
        if self.original_deck_id == 0 {
            self.deck_id = deck_id;
            return;
        }
        if self.original_due != 0 {
            self.due = self.original_due;
        }
        self.original_due = 0;
        if self.queue == CardQueue::Preview {
            self.queue = restored_queue(self.card_type, self.due);
        }
        self.deck_id = deck_id;
        self.original_deck_id = 0;
    }
}

#[must_use]
pub const fn restored_queue(card_type: CardType, due: i64) -> CardQueue {
    match card_type {
        CardType::New => CardQueue::New,
        CardType::Review => CardQueue::Review,
        CardType::Learning | CardType::Relearning => {
            if crate::Timing::is_unix_due(due) {
                CardQueue::Learning
            } else {
                CardQueue::DayLearning
            }
        }
    }
}
