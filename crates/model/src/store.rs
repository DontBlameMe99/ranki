use crate::Card;
use crate::Id;
use crate::Note;
use crate::RevLog;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AddNoteOptions {
    pub allow_duplicate: bool,
    pub duplicate_scope: DuplicateScope,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DuplicateScope {
    pub deck: Option<DuplicateDeck>,
    pub models: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DuplicateDeck {
    pub id: Option<Id>,
    pub children: bool,
}

impl DuplicateDeck {
    #[must_use]
    pub const fn new(id: Id) -> Self {
        Self {
            id: Some(id),
            children: false,
        }
    }
}

impl DuplicateScope {
    #[must_use]
    pub const fn new_collection() -> Self {
        Self {
            deck: None,
            models: false,
        }
    }

    #[must_use]
    pub const fn deck(deck_id: Option<Id>) -> Self {
        Self {
            deck: Some(DuplicateDeck {
                id: deck_id,
                children: false,
            }),
            models: false,
        }
    }

    #[must_use]
    pub const fn checking_children(mut self, children: bool) -> Self {
        if let Some(mut deck) = self.deck {
            deck.children = children;
            self.deck = Some(deck);
        }
        self
    }

    #[must_use]
    pub const fn checking_all_models(mut self, models: bool) -> Self {
        self.models = models;
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagEdit {
    pub add: Vec<String>,
    pub remove: Vec<String>,
}

impl TagEdit {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            add: Vec::new(),
            remove: Vec::new(),
        }
    }

    #[must_use]
    pub fn adding(tags: &[String]) -> Self {
        Self {
            add: tags.to_vec(),
            remove: Vec::new(),
        }
    }

    #[must_use]
    pub fn removing(tags: &[String]) -> Self {
        Self {
            add: Vec::new(),
            remove: tags.to_vec(),
        }
    }

    #[must_use]
    pub fn between(add: &[String], remove: &[String]) -> Self {
        Self {
            add: add.to_vec(),
            remove: remove.to_vec(),
        }
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DueCardsQuery {
    pub deck_id: Option<Id>,
    pub limit: usize,
}

impl DueCardsQuery {
    #[must_use]
    pub const fn all(limit: usize) -> Self {
        Self {
            deck_id: None,
            limit,
        }
    }

    #[must_use]
    pub const fn deck(deck_id: Id, limit: usize) -> Self {
        Self {
            deck_id: Some(deck_id),
            limit,
        }
    }
}

#[derive(Clone, Debug)]
pub struct BrowseCard {
    pub card_id: Id,
    pub deck_id: Id,
    /// Anki's sort field: the first field with formatting removed.
    /// Stores that cannot read it leave this empty.
    pub sort_field: String,
    /// New cards: a position. Learning cards: Unix seconds. Review cards: a day number.
    pub due: i64,
    /// Ordering key: review day numbers convert to approximate Unix seconds; the others keep their stored value.
    pub due_key: i64,
    pub interval: i32,
    pub reps: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagUsage {
    pub name: String,
    pub notes: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemovedCards {
    pub cards: Vec<Card>,
    pub notes: Vec<Note>,
    pub logs: Vec<RevLog>,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invalid data: {0}")]
    InvalidData(String),
    #[error("storage failure: {0}")]
    Backend(String),
    #[error("unsupported operation: {0}")]
    Unsupported(String),
}

/// `done_today` counts each answered card once; manual and rescheduled rows never count.
/// A learning card answered today can still be due today, so `done_today` can overlap counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DueForecast {
    pub counts: Vec<usize>,
    pub done_today: usize,
}
