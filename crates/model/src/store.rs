//! Synchronous collection access shared by storage and the UI.

use std::collections::HashMap;

use crate::AppliedReview;
use crate::Card;
use crate::CardWithNote;
use crate::Deck;
use crate::DeckFsrsConfig;
use crate::DeckStats;
use crate::DeckSteps;
use crate::DeckTotals;
use crate::ExamPlan;
use crate::ExamStatus;
use crate::Id;
use crate::LoadBalance;
use crate::NewNote;
use crate::Note;
use crate::NoteModel;
use crate::RevLog;
use crate::ReviewDecision;
use crate::StockModelKind;
use crate::Timing;
use crate::UndoReviewContext;
use crate::options::AnkiConfig;
use crate::options::ApplyReviewOptions;
use crate::options::DeckPreset;
use crate::options::DeckSettings;

/// Options for the store's first-field duplicate check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AddNoteOptions {
    pub allow_duplicate: bool,
    pub duplicate_scope: DuplicateScope,
}

/// Selects which existing notes take part in a duplicate check.
#[expect(
    clippy::struct_excessive_bools,
    reason = "AnkiConnect exposes three independent duplicate-scope flags"
)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DuplicateScope {
    /// Check only notes with cards in the selected deck.
    pub use_deck: bool,
    /// Deck to check. With `use_deck`, `None` matches no existing note.
    pub deck_id: Option<Id>,
    pub check_children: bool,
    pub check_all_models: bool,
}

impl AddNoteOptions {
    /// Creates options that permit a duplicate on the first field.
    #[must_use]
    pub const fn allowing_duplicates() -> Self {
        Self {
            allow_duplicate: true,
            duplicate_scope: DuplicateScope::new_collection(),
        }
    }
}

impl DuplicateScope {
    /// Creates the default collection-wide scope for the note's model.
    #[must_use]
    pub const fn new_collection() -> Self {
        Self {
            use_deck: false,
            deck_id: None,
            check_children: false,
            check_all_models: false,
        }
    }
}

/// One card matched by a browse search, with what the table needs to group
/// and order it before the card and note are read.
#[derive(Clone, Debug)]
pub struct BrowseCard {
    pub card_id: Id,
    pub deck_id: Id,
    /// Anki's sort field for the note: the first field with formatting
    /// removed. Stores that cannot read it leave this empty.
    pub sort_field: String,
}

/// One tag and how many notes carry it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagUsage {
    pub name: String,
    pub notes: usize,
}

/// Cards, notes, and review logs a removal deleted, as [`Store::remove_cards`]
/// returns them and [`Store::restore_removed`] puts them back.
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

/// Synchronous collection access. Implementations must be atomic per call.
pub trait Store {
    /// Lists the decks shown to the user. An empty default deck with no
    /// subdecks is omitted, as in Anki.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn decks(&self) -> Result<Vec<Deck>, StoreError>;

    /// Creates a deck and returns it.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the name is invalid or the write fails.
    fn create_deck(&mut self, name: &str) -> Result<Deck, StoreError>;

    /// Deletes a deck and every deck below it in the `A::B` hierarchy.
    ///
    /// Cards in those decks are deleted with their review logs. Notes are
    /// deleted when no cards remain, and grave rows are written for every
    /// deleted card, note, and deck. Media files are left in place because
    /// Anki's collection schema has no media ownership table and a file can
    /// be shared by notes outside the deleted subtree. The Default deck
    /// (id 1) cannot be deleted.
    ///
    /// Implementations that cannot delete decks return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the deck is missing, is the Default deck,
    /// or the write fails.
    fn remove_deck(&mut self, id: Id) -> Result<(), StoreError> {
        Err(StoreError::Unsupported(format!(
            "remove_deck is not supported for deck {id}"
        )))
    }

    /// Renames a deck and every subdeck, preserving all ids.
    ///
    /// Names use Anki's `A::B` hierarchy. An empty name, an empty name
    /// segment, or a name that collides with another deck is rejected. The
    /// collection's `col.decks` JSON is updated in the same write.
    ///
    /// Implementations that cannot rename decks return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the deck is missing, the name is invalid,
    /// or the write fails.
    fn rename_deck(&mut self, id: Id, name: &str) -> Result<Deck, StoreError> {
        Err(StoreError::Unsupported(format!(
            "rename_deck is not supported for deck {id} to {name}"
        )))
    }

    /// Reads a deck's filtered definition, when it is a filtered deck.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn filtered_deck(
        &self,
        _deck_id: Id,
    ) -> Result<Option<crate::FilteredDeck>, StoreError> {
        Ok(None)
    }

    /// Creates a filtered deck, fills it and returns its id and card count.
    ///
    /// Implementations that cannot create filtered decks return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the name is invalid, the search matches
    /// nothing and `allow_empty` is false, or the write fails.
    #[expect(
        clippy::too_many_arguments,
        reason = "name, definition and the empty-search override are distinct"
    )]
    fn create_filtered_deck(
        &mut self,
        _name: &str,
        _definition: &crate::FilteredDeck,
        _allow_empty: bool,
    ) -> Result<(Id, usize), StoreError> {
        Err(StoreError::Unsupported(String::from(
            "filtered decks are not supported",
        )))
    }

    /// Replaces a filtered deck's definition and refills it.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the deck is not filtered, the search
    /// matches nothing and `allow_empty` is false, or the write fails.
    #[expect(
        clippy::too_many_arguments,
        reason = "deck, definition and the empty-search override are distinct"
    )]
    fn update_filtered_deck(
        &mut self,
        _deck_id: Id,
        _definition: &crate::FilteredDeck,
        _allow_empty: bool,
    ) -> Result<usize, StoreError> {
        Err(StoreError::Unsupported(String::from(
            "filtered decks are not supported",
        )))
    }

    /// Puts a filtered deck's cards back and gathers them again.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the deck is not filtered or the write fails.
    fn rebuild_filtered_deck(
        &mut self,
        _deck_id: Id,
    ) -> Result<usize, StoreError> {
        Err(StoreError::Unsupported(String::from(
            "filtered decks are not supported",
        )))
    }

    /// Returns every card in a filtered deck to its home deck.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the deck is not filtered or the write fails.
    fn empty_filtered_deck(
        &mut self,
        _deck_id: Id,
    ) -> Result<usize, StoreError> {
        Err(StoreError::Unsupported(String::from(
            "filtered decks are not supported",
        )))
    }

    /// Lists note models with their templates.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn models(&self) -> Result<Vec<NoteModel>, StoreError>;

    /// Lists the ids of the note types that at least one card belongs to.
    ///
    /// Implementations without note type storage return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn models_with_cards(&self) -> Result<Vec<Id>, StoreError> {
        Err(StoreError::Unsupported(
            "note type usage is not supported by this store".to_owned(),
        ))
    }

    /// Lists every note type with the number of notes it has, leaving out
    /// types with none.
    ///
    /// Implementations without note storage return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn model_note_counts(&self) -> Result<HashMap<Id, usize>, StoreError> {
        Err(StoreError::Unsupported(
            "note counts are not supported by this store".to_owned(),
        ))
    }

    /// Lists distinct tags already used by notes in the collection.
    ///
    /// Implementations without tag storage return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn tags(&self) -> Result<Vec<String>, StoreError> {
        Err(StoreError::Unsupported(
            "tags are not supported by this store".to_owned(),
        ))
    }
    /// Lists every tag with the number of notes carrying it.
    ///
    /// Implementations without tag storage return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn tag_counts(&self) -> Result<Vec<TagUsage>, StoreError> {
        Err(StoreError::Unsupported(
            "tag counts are not supported by this store".to_owned(),
        ))
    }

    /// Renames a tag and the tags under it on every note that carries them,
    /// merging into a tag that already exists. Returns how many notes changed.
    ///
    /// # Errors
    /// Returns [`StoreError`] if either name is empty or the write fails.
    fn rename_tag(
        &mut self,
        _from: &str,
        _to: &str,
    ) -> Result<usize, StoreError> {
        Err(StoreError::Unsupported(
            "tag renames are not supported by this store".to_owned(),
        ))
    }

    /// Removes a tag and the tags under it from every note that carries them.
    /// Returns how many notes changed.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the write fails.
    fn remove_tag(&mut self, _tag: &str) -> Result<usize, StoreError> {
        Err(StoreError::Unsupported(
            "tag removal is not supported by this store".to_owned(),
        ))
    }

    /// Removes several tags and the tags under them, in one pass when the
    /// store can. Returns how many notes changed.
    ///
    /// # Errors
    /// Returns [`StoreError`] if a write fails.
    fn remove_tags(&mut self, tags: &[String]) -> Result<usize, StoreError> {
        let mut changed = 0_usize;
        for tag in tags {
            changed = changed.saturating_add(self.remove_tag(tag)?);
        }
        Ok(changed)
    }

    /// Lists the tags that no note carries, leaving a parent tag while a note
    /// carries a tag under it.
    ///
    /// Implementations without tag storage return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn unused_tags(&self) -> Result<Vec<String>, StoreError> {
        Err(StoreError::Unsupported(
            "tag reads are not supported by this store".to_owned(),
        ))
    }

    /// Deletes every tag that no note carries, and returns how many were
    /// deleted. A parent tag stays while a note carries a tag under it.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the write fails.
    fn remove_unused_tags(&mut self) -> Result<usize, StoreError> {
        Err(StoreError::Unsupported(
            "tag removal is not supported by this store".to_owned(),
        ))
    }

    /// Registers a tag so completions offer it before any note carries it,
    /// and returns the name as stored.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the name is empty, the collection already
    /// holds that tag without case, or the write fails.
    fn register_tag(&mut self, _tag: &str) -> Result<String, StoreError> {
        Err(StoreError::Unsupported(
            "tag registration is not supported by this store".to_owned(),
        ))
    }

    /// Installs a stock note type and returns the stored model.
    ///
    /// Returns the collection's existing model when it already has that stock
    /// type, so the call is safe to repeat.
    ///
    /// Implementations that cannot install models return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the write fails.
    fn ensure_model(
        &mut self,
        kind: StockModelKind,
    ) -> Result<NoteModel, StoreError> {
        Err(StoreError::Unsupported(format!(
            "ensure_model is not supported for {}",
            kind.name()
        )))
    }

    /// Creates a note type and returns it with its stored id and name.
    ///
    /// `model.id` is ignored. The name must be free: the collection compares
    /// it without case, so a duplicate is refused.
    ///
    /// Implementations without note type writes return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] when the definition is invalid, for an empty
    /// name, a name already in use, no field, no card template, or a write
    /// failure.
    fn create_model(
        &mut self,
        _model: &NoteModel,
    ) -> Result<NoteModel, StoreError> {
        Err(StoreError::Unsupported(
            "note type creation is not supported by this store".to_owned(),
        ))
    }

    /// Replaces a note type's name, fields, card templates, CSS, and sort
    /// field.
    ///
    /// Field data follows the note type: with the same field count, field `i`
    /// keeps the text of field `i`, so a rename keeps its notes. A field that
    /// grows or shrinks the count is matched by name, and an unmatched field
    /// is empty on every note. Cards follow template ordinals: removing a
    /// template removes its cards, and adding one fills in the cards the new
    /// template makes.
    ///
    /// # Errors
    /// Returns [`StoreError`] when the note type is missing, the definition is
    /// invalid, or the write fails.
    fn update_model(&mut self, _model: &NoteModel) -> Result<(), StoreError> {
        Err(StoreError::Unsupported(
            "note type updates are not supported by this store".to_owned(),
        ))
    }

    /// Deletes a note type with every note and card of it.
    ///
    /// The last note type of a collection is kept, so a collection always has
    /// one to add cards with.
    ///
    /// # Errors
    /// Returns [`StoreError`] when the note type is missing or the write
    /// fails.
    fn remove_model(&mut self, _id: Id) -> Result<(), StoreError> {
        Err(StoreError::Unsupported(
            "note type deletion is not supported by this store".to_owned(),
        ))
    }

    /// Finds card ids matching an Anki-style search query.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the query is invalid or the search fails.
    fn find_cards(&self, query: &str) -> Result<Vec<Id>, StoreError>;
    /// Finds cards matching a search query with the deck and sort field the
    /// browser groups and orders its table by.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the query is invalid or the search fails.
    fn browse_cards(&self, query: &str) -> Result<Vec<BrowseCard>, StoreError>;

    /// Returns cards due in a deck, including subdecks.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    #[expect(
        clippy::too_many_arguments,
        reason = "the store contract fixes these arguments"
    )]
    fn due_cards(
        &self,
        deck_id: Option<Id>,
        limit: usize,
        now_secs: i64,
    ) -> Result<Vec<Card>, StoreError>;

    /// Returns the cards of a deck, including subdecks.
    ///
    /// The deck options estimate reads the FSRS state of these cards. Stores
    /// without a bulk card read return an empty list.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn deck_cards(&self, _deck_id: Id) -> Result<Vec<Card>, StoreError> {
        Ok(Vec::new())
    }

    /// Returns Anki's learn-ahead window in seconds, `collapseTime`.
    ///
    /// Stores without collection config use the default of 1200 seconds.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the collection cannot be read.
    fn learn_ahead_secs(&self) -> Result<i64, StoreError> {
        Ok(1200)
    }

    /// Returns the collection-wide Anki config, including the rollover hour.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn anki_config(&self) -> Result<AnkiConfig, StoreError> {
        Ok(AnkiConfig::default())
    }

    /// Sets the collection-wide Anki day rollover hour, `0..=23`.
    ///
    /// Stores that cannot write collection config return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if `hour` is invalid or the write fails.
    fn set_rollover(&mut self, hour: u8) -> Result<(), StoreError> {
        Err(StoreError::Unsupported(format!(
            "set_rollover is not supported for hour {hour}"
        )))
    }

    /// Returns the learning and relearning steps configured for a deck.
    ///
    /// Implementations without deck presets return
    /// [`StoreError::Unsupported`], and callers fall back to Anki's defaults.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection metadata cannot be read.
    fn deck_steps(&self, _deck_id: Id) -> Result<DeckSteps, StoreError> {
        Err(StoreError::Unsupported(
            "deck steps are not supported by this store".to_owned(),
        ))
    }

    /// Returns the FSRS parameters and maximum interval of a deck's preset.
    ///
    /// A preset without saved weights uses Anki's default parameters. Stores
    /// without preset metadata return `None`, so callers keep their own model.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection metadata cannot be read.
    fn deck_fsrs_config(
        &self,
        _deck_id: Id,
    ) -> Result<Option<DeckFsrsConfig>, StoreError> {
        Ok(None)
    }

    /// Returns the answer-time cap of the preset used by a deck.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection metadata cannot be read.
    fn max_taken_secs(&self, _deck_id: Id) -> Result<u32, StoreError> {
        Ok(60)
    }

    /// Returns the starting ease of the preset used by a deck, in
    /// thousandths, or `None` when the store has no preset for it.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection metadata cannot be read.
    fn initial_ease(&self, _deck_id: Id) -> Result<Option<u32>, StoreError> {
        Ok(None)
    }

    /// Returns the effective desired retention of a deck, including its
    /// deck-specific override.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection metadata cannot be read.
    fn desired_retention(
        &self,
        _deck_id: Id,
    ) -> Result<Option<f32>, StoreError> {
        Ok(None)
    }

    /// Returns the review load the load balancer spreads a deck's cards
    /// across, starting today, or `None` when balancing is off.
    ///
    /// `note_id` is the note whose siblings the balancer should avoid.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    #[expect(
        clippy::too_many_arguments,
        reason = "a window needs the deck, the note and the day boundaries"
    )]
    fn load_balance(
        &self,
        _deck_id: Id,
        _note_id: Id,
        _timing: &Timing,
    ) -> Result<Option<LoadBalance>, StoreError> {
        Ok(None)
    }

    /// Reports whether the collection spreads reviews across nearby days.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection config cannot be read.
    fn load_balancer_enabled(&self) -> Result<bool, StoreError> {
        Ok(true)
    }

    /// Turns the collection's load balancer on or off.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection config cannot be written.
    fn set_load_balancer_enabled(
        &mut self,
        _enabled: bool,
    ) -> Result<(), StoreError> {
        Err(StoreError::Unsupported(
            "the load balancer setting is not supported by this store"
                .to_owned(),
        ))
    }

    /// Reads the options shown for a deck's settings editor.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection metadata cannot be read.
    fn deck_settings(
        &self,
        _deck_id: Id,
    ) -> Result<Option<DeckSettings>, StoreError> {
        Ok(None)
    }

    /// Writes a deck's settings, including its preset and deck overrides.
    ///
    /// # Errors
    /// Returns [`StoreError`] if validation or the write fails.
    fn write_deck_settings(
        &mut self,
        _deck_id: Id,
        _settings: &DeckSettings,
    ) -> Result<(), StoreError> {
        Err(StoreError::Unsupported(
            "deck settings are not supported by this store".to_owned(),
        ))
    }

    /// Returns the Anki deck presets available in this collection.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection metadata cannot be read.
    fn deck_presets(&self) -> Result<Vec<DeckPreset>, StoreError> {
        Ok(Vec::new())
    }

    /// Returns every stored exam plan.
    ///
    /// Stores without collection config return no plans.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection config cannot be read.
    fn exam_plans(&self) -> Result<Vec<ExamPlan>, StoreError> {
        Ok(Vec::new())
    }

    /// Stores a deck's exam plan, replacing the plan it already had.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the plan is invalid, names a missing deck, or
    /// the write fails.
    fn write_exam_plan(&mut self, _plan: &ExamPlan) -> Result<(), StoreError> {
        Err(StoreError::Unsupported(
            "exam plans are not supported by this store".to_owned(),
        ))
    }

    /// Removes a deck's exam plan, returning whether one was stored.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection config cannot be written.
    fn delete_exam_plan(&mut self, _deck: Id) -> Result<bool, StoreError> {
        Ok(false)
    }

    /// Projects every stored plan as of `now_secs`.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn exam_status(
        &self,
        _now_secs: i64,
    ) -> Result<Vec<ExamStatus>, StoreError> {
        Ok(Vec::new())
    }

    /// Projects one plan without storing it, so a dialog can preview it.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the deck is missing or the collection cannot
    /// be read.
    fn exam_preview(
        &self,
        _plan: &ExamPlan,
        _now_secs: i64,
    ) -> Result<ExamStatus, StoreError> {
        Err(StoreError::Unsupported(
            "exam plans are not supported by this store".to_owned(),
        ))
    }

    /// Writes one Anki deck preset, replacing it when the id already exists.
    ///
    /// Stores that cannot write preset metadata return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the preset is invalid or the write fails.
    fn write_preset(&mut self, preset: &DeckPreset) -> Result<(), StoreError> {
        Err(StoreError::Unsupported(format!(
            "write_preset is not supported for preset {}",
            preset.id
        )))
    }

    /// Returns the time of a card's last review log, in Unix seconds.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn last_review_secs(
        &self,
        _card_id: Id,
    ) -> Result<Option<i64>, StoreError> {
        Ok(None)
    }

    /// Loads one card by id.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn card(&self, id: Id) -> Result<Option<Card>, StoreError>;

    /// Loads one note by id.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn note(&self, id: Id) -> Result<Option<Note>, StoreError>;
    /// Loads cards and their notes in one store call.
    ///
    /// Missing cards or notes are skipped. Stores may override this to avoid
    /// reopening or requerying the collection for every id.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the collection cannot be read.
    #[expect(
        clippy::excessive_nesting,
        reason = "batch loading skips missing cards and notes in one loop"
    )]
    fn cards_with_notes(
        &self,
        ids: &[Id],
    ) -> Result<Vec<CardWithNote>, StoreError> {
        let mut loaded = Vec::with_capacity(ids.len());
        for id in ids {
            let Some(card) = self.card(*id)? else {
                continue;
            };
            let Some(note) = self.note(card.note_id)? else {
                continue;
            };
            loaded.push((card, note));
        }
        Ok(loaded)
    }

    /// Adds a note and its generated cards.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the note is invalid or the write fails.
    fn add_note(&mut self, note: &NewNote) -> Result<Vec<Id>, StoreError>;

    /// Adds a note with explicit duplicate-check options.
    ///
    /// Stores that do not implement scoped checks fall back to [`Self::add_note`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the note is invalid or the write fails.
    fn add_note_with_options(
        &mut self,
        note: &NewNote,
        _options: &AddNoteOptions,
    ) -> Result<Vec<Id>, StoreError> {
        self.add_note(note)
    }

    /// Replaces fields, tags, note type, and deck of an existing note.
    ///
    /// Card ids and review history are preserved. Every card of the note
    /// moves to `deck_id`. A new note type keeps the cards whose ordinal it
    /// still produces, drops the rest, and adds the ordinals it asks for.
    /// Implementations that cannot edit notes return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the note, model, or deck is missing, the
    /// field count does not match the model, or the write fails.
    fn update_note(
        &mut self,
        _note: &Note,
        _deck_id: Id,
    ) -> Result<(), StoreError> {
        Err(StoreError::Unsupported(
            "update_note is not supported by this store".to_owned(),
        ))
    }

    /// Replaces a note's fields, tags, and note type, leaving its cards in the
    /// decks they are in.
    ///
    /// A new note type keeps the cards whose ordinal it still produces, drops
    /// the rest, and adds the ordinals it asks for. Returns the cards it
    /// dropped, so a caller holding a study session can forget them.
    /// Implementations that cannot edit notes return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the note or model is missing, the field count
    /// does not match the model, or the write fails.
    fn update_note_type(
        &mut self,
        _note: &Note,
    ) -> Result<Vec<Id>, StoreError> {
        Err(StoreError::Unsupported(
            "update_note_type is not supported by this store".to_owned(),
        ))
    }

    /// Adds and removes tags on notes, leaving their cards where they are.
    ///
    /// Tag names are matched without case. Returns the number of notes whose
    /// tags changed. Implementations that cannot edit tags return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if a note cannot be read or written.
    #[expect(
        clippy::too_many_arguments,
        reason = "the store contract fixes the notes, the tags to add and the tags to drop"
    )]
    fn edit_note_tags(
        &mut self,
        _note_ids: &[Id],
        _add: &[String],
        _remove: &[String],
    ) -> Result<usize, StoreError> {
        Err(StoreError::Unsupported(
            "edit_note_tags is not supported by this store".to_owned(),
        ))
    }

    /// Buries cards for the rest of the day, Anki's manual bury.
    ///
    /// Cards restore through the day rollover, or through
    /// [`Self::unbury_cards`]. Returns the number of cards buried.
    /// Implementations that cannot bury cards return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the cards cannot be written.
    fn bury_cards(&mut self, _ids: &[Id]) -> Result<usize, StoreError> {
        Err(StoreError::Unsupported(
            "bury_cards is not supported by this store".to_owned(),
        ))
    }

    /// Restores buried cards to the queue their type and due date imply.
    ///
    /// Cards that are not buried are left alone. Returns the number of cards
    /// restored. Implementations that cannot unbury cards return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the cards cannot be read or written.
    fn unbury_cards(&mut self, _ids: &[Id]) -> Result<usize, StoreError> {
        Err(StoreError::Unsupported(
            "unbury_cards is not supported by this store".to_owned(),
        ))
    }

    /// Deletes one card, its review log, and its note when no cards remain.
    ///
    /// Implementations that cannot delete cards return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the card is missing or the write fails.
    fn remove_card(&mut self, id: Id) -> Result<(), StoreError> {
        Err(StoreError::Unsupported(format!(
            "remove_card is not supported for card {id}"
        )))
    }

    /// Deletes cards with their review logs, deletes the notes left without
    /// cards, writes their graves, and returns what it deleted so
    /// [`Self::restore_removed`] can put it back.
    ///
    /// Implementations that cannot delete cards return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if a card is missing or the write fails.
    fn remove_cards(
        &mut self,
        _ids: &[Id],
    ) -> Result<RemovedCards, StoreError> {
        Err(StoreError::Unsupported(String::from(
            "remove_cards is not supported by this store",
        )))
    }

    /// Puts back what [`Self::remove_cards`] deleted, with the ids, fields,
    /// tags, and scheduling it had.
    ///
    /// Notes still in the collection are left as they are, and the graves the
    /// removal wrote are dropped. Implementations that cannot put cards back
    /// return [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the write fails.
    fn restore_removed(
        &mut self,
        _removed: &RemovedCards,
    ) -> Result<(), StoreError> {
        Err(StoreError::Unsupported(String::from(
            "restore_removed is not supported by this store",
        )))
    }

    /// Persists a scheduled review and its log entry atomically.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the card does not exist or the write fails.
    fn apply_review(
        &mut self,
        decision: &ReviewDecision,
    ) -> Result<Id, StoreError>;

    /// Persists a review with leech-marking options.
    ///
    /// Stores that do not handle leech options fall back to [`Self::apply_review`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the card does not exist or the write fails.
    fn apply_review_with_options(
        &mut self,
        decision: &ReviewDecision,
        _options: &ApplyReviewOptions,
    ) -> Result<Id, StoreError> {
        self.apply_review(decision)
    }

    /// Persists a review and reports side effects on the note.
    ///
    /// Stores without leech support fall back to [`Self::apply_review`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the card does not exist or the write fails.
    fn apply_review_with_effects(
        &mut self,
        decision: &ReviewDecision,
        _options: &ApplyReviewOptions,
    ) -> Result<AppliedReview, StoreError> {
        self.apply_review(decision).map(AppliedReview::from)
    }

    /// Writes card state without creating a review log.
    ///
    /// The card's stored modification time and sync revision must still match
    /// `card`, so a stale edit is rejected.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the card changed or the write fails.
    fn update_card(
        &mut self,
        card: &Card,
        now_secs: i64,
    ) -> Result<(), StoreError> {
        let _ = (card, now_secs);
        Err(StoreError::Unsupported(
            "update_card is not supported by this store".to_owned(),
        ))
    }

    /// Marks one card suspended (`queue = -1`) without writing a review log.
    ///
    /// The card's stored modification time and sync revision must still match
    /// `card`, so a stale suspend is rejected.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the card changed or the write fails.
    fn suspend_card(&mut self, card: &Card) -> Result<(), StoreError> {
        Err(StoreError::Unsupported(format!(
            "suspend_card is not supported for card {}",
            card.id
        )))
    }

    /// Marks one card manually buried (`queue = -3`) without a review log, so
    /// it leaves today's queues and returns after the day rolls over.
    ///
    /// The card's stored modification time and sync revision must still match
    /// `card`, so a stale bury is rejected.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the card changed or the write fails.
    fn bury_card(&mut self, card: &Card) -> Result<(), StoreError> {
        Err(StoreError::Unsupported(format!(
            "bury_card is not supported for card {}",
            card.id
        )))
    }

    /// Reverses one persisted review: deletes the review log and restores the
    /// card row to the snapshot taken before that review.
    ///
    /// Returns `Ok(false)` when the log is already gone, so a retried undo is
    /// not an error. Implementations that cannot reverse writes return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the card is missing or the write fails.
    fn undo_review(
        &mut self,
        before: &Card,
        _revlog_id: Id,
    ) -> Result<bool, StoreError> {
        Err(StoreError::Unsupported(format!(
            "undo_review is not supported for card {}",
            before.id
        )))
    }

    /// Reverses a review and restores note tags changed by leech marking.
    ///
    /// `before_note` is the note snapshot taken before the review, when leech
    /// marking changed its tags. Stores without note undo fall back to
    /// [`Self::undo_review`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the card or note cannot be restored.
    #[expect(
        clippy::too_many_arguments,
        reason = "undo needs the card, note snapshot, and review log id"
    )]
    fn undo_review_with_note(
        &mut self,
        before: &Card,
        _before_note: Option<&Note>,
        revlog_id: Id,
    ) -> Result<bool, StoreError> {
        self.undo_review(before, revlog_id)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "undo needs the card, review log id, and context"
    )]
    /// Reverses a review using values captured when it was applied.
    ///
    /// `context.answer_day` is the study day charged by the review, so a later
    /// rollover change cannot move the counter adjustment. When
    /// `leech_tag_added` is true, only that tag is removed from the note.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the card or note cannot be restored.
    fn undo_review_with_context(
        &mut self,
        before: &Card,
        revlog_id: Id,
        _context: &UndoReviewContext<'_>,
    ) -> Result<bool, StoreError> {
        self.undo_review(before, revlog_id)
    }

    /// Returns every review log, ordered by card and then by log id.
    ///
    /// Implementations without a review history return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn review_history(&self) -> Result<Vec<RevLog>, StoreError> {
        Err(StoreError::Unsupported(
            "review_history is not supported by this store".to_owned(),
        ))
    }
    /// Counts review logs newer than `cutoff_ms`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the collection cannot be read.
    fn review_count_since(&self, cutoff_ms: i64) -> Result<u32, StoreError> {
        let count = self
            .review_history()?
            .iter()
            .filter(|log| log.id > cutoff_ms)
            .count();
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// Counts scheduled cards for each of the next `days` Anki days.
    ///
    /// The first entry is today. It includes overdue cards and learning cards
    /// due before the next day rollover. New cards have no scheduled day and
    /// are excluded.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn due_forecast(
        &self,
        _days: usize,
        _now_secs: i64,
    ) -> Result<Vec<usize>, StoreError> {
        Err(StoreError::Unsupported(
            "due_forecast is not supported by this store".to_owned(),
        ))
    }

    /// Returns card counts for a deck.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn stats(
        &self,
        deck_id: Option<Id>,
        now_secs: i64,
    ) -> Result<DeckStats, StoreError>;

    /// Returns due card counts for every deck at `now_secs`, each including
    /// its subdecks.
    ///
    /// Implementations without a batch query return
    /// [`StoreError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn deck_stats(&self, _now_secs: i64) -> Result<DeckTotals, StoreError> {
        Err(StoreError::Unsupported(
            "deck_stats is not supported by this store".to_owned(),
        ))
    }
    /// Keeps resources for a burst of related store calls.
    ///
    /// Stores that normally release their connection between calls may use
    /// this to avoid repeated setup and durability work during a study session.
    ///
    /// # Errors
    /// Returns an error when the store cannot start the burst.
    fn begin_session(&self) -> Result<(), StoreError> {
        Ok(())
    }

    /// Releases resources acquired by [`Self::begin_session`].
    fn end_session(&self) {}

    /// Returns the collection modification timestamp in seconds.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection cannot be read.
    fn collection_modified(&self) -> Result<i64, StoreError>;

    /// Returns the collection creation time in Unix seconds.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the collection cannot be read.
    fn collection_created(&self) -> Result<i64, StoreError>;

    /// Returns Anki's current day boundary information.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection metadata cannot be read.
    fn timing(&self, now_secs: i64) -> Result<Timing, StoreError> {
        Ok(Timing::v1(now_secs, self.collection_created()?))
    }

    /// Returns the collection's local offset from UTC at `now_secs`, in
    /// seconds west of UTC, so review times can be shown on the clock the
    /// reader used.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the local offset cannot be read.
    fn local_utc_offset(&self, _now_secs: i64) -> Result<i32, StoreError> {
        Ok(0)
    }
}
