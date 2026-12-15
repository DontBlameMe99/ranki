use std::collections::HashMap;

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
use crate::Settings;
use crate::StockModelKind;
use crate::Timing;
use crate::options::AnkiConfig;
use crate::options::DeckPreset;
use crate::options::DeckSettings;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AddNoteOptions {
    pub allow_duplicate: bool,
    pub duplicate_scope: DuplicateScope,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "AnkiConnect exposes three independent duplicate-scope flags"
)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DuplicateScope {
    pub use_deck: bool,
    /// With `use_deck`, None matches no existing note.
    pub deck_id: Option<Id>,
    pub check_children: bool,
    pub check_all_models: bool,
}

impl DuplicateScope {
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

fn unsupported<T>(message: impl Into<String>) -> Result<T, StoreError> {
    Err(StoreError::Unsupported(message.into()))
}

/// `done_today` counts each answered card once; manual and rescheduled rows never count.
/// A learning card answered today can still be due today, so `done_today` can overlap counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DueForecast {
    pub counts: Vec<usize>,
    pub done_today: usize,
}

/// Synchronous collection access. Implementations must be atomic per call.
/// Every method returns [`StoreError`] when the collection cannot be read or written.
pub trait Store {
    /// Omit an empty default deck with no subdecks, as in Anki.
    fn decks(&self) -> Result<Vec<Deck>, StoreError>;

    fn create_deck(&mut self, name: &str) -> Result<Deck, StoreError>;

    /// Cards, their review logs, cardless notes, and graves for all of them are deleted.
    /// Media files stay: Anki has no media ownership table and files can be shared outside the subtree.
    /// The Default deck (id 1) cannot be deleted.
    fn remove_deck(&mut self, id: Id) -> Result<(), StoreError> {
        unsupported(format!("remove_deck is not supported for deck {id}"))
    }

    /// Preserves every deck id. Rejects an empty name, an empty segment, or a colliding name.
    fn rename_deck(&mut self, id: Id, name: &str) -> Result<Deck, StoreError> {
        unsupported(format!(
            "rename_deck is not supported for deck {id} to {name}"
        ))
    }

    fn filtered_deck(
        &self,
        _deck_id: Id,
    ) -> Result<Option<crate::FilteredDeck>, StoreError> {
        Ok(None)
    }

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
        unsupported("filtered decks are not supported")
    }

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
        unsupported("filtered decks are not supported")
    }

    fn rebuild_filtered_deck(
        &mut self,
        _deck_id: Id,
    ) -> Result<usize, StoreError> {
        unsupported("filtered decks are not supported")
    }

    fn empty_filtered_deck(
        &mut self,
        _deck_id: Id,
    ) -> Result<usize, StoreError> {
        unsupported("filtered decks are not supported")
    }

    fn models(&self) -> Result<Vec<NoteModel>, StoreError>;

    fn models_with_cards(&self) -> Result<Vec<Id>, StoreError> {
        unsupported("note type usage is not supported by this store".to_owned())
    }

    fn model_note_counts(&self) -> Result<HashMap<Id, usize>, StoreError> {
        unsupported("note counts are not supported by this store".to_owned())
    }

    fn tags(&self) -> Result<Vec<String>, StoreError> {
        unsupported("tags are not supported by this store".to_owned())
    }
    fn tag_counts(&self) -> Result<Vec<TagUsage>, StoreError> {
        unsupported("tag counts are not supported by this store".to_owned())
    }

    fn rename_tag(
        &mut self,
        _from: &str,
        _to: &str,
    ) -> Result<usize, StoreError> {
        unsupported("tag renames are not supported by this store".to_owned())
    }

    fn remove_tag(&mut self, _tag: &str) -> Result<usize, StoreError> {
        unsupported("tag removal is not supported by this store".to_owned())
    }

    fn remove_tags(&mut self, tags: &[String]) -> Result<usize, StoreError> {
        let mut changed = 0_usize;
        for tag in tags {
            changed = changed.saturating_add(self.remove_tag(tag)?);
        }
        Ok(changed)
    }

    /// A parent tag stays while a note carries a tag under it.
    fn unused_tags(&self) -> Result<Vec<String>, StoreError> {
        unsupported("tag reads are not supported by this store".to_owned())
    }

    fn remove_unused_tags(&mut self) -> Result<usize, StoreError> {
        unsupported("tag removal is not supported by this store".to_owned())
    }

    fn register_tag(&mut self, _tag: &str) -> Result<String, StoreError> {
        unsupported(
            "tag registration is not supported by this store".to_owned(),
        )
    }

    /// Safe to repeat: returns the existing stock model when the collection already has it.
    fn ensure_model(
        &mut self,
        kind: StockModelKind,
    ) -> Result<NoteModel, StoreError> {
        unsupported(format!(
            "ensure_model is not supported for {}",
            kind.name()
        ))
    }

    /// model.id is ignored. The name must be free, compared without case.
    fn create_model(
        &mut self,
        _model: &NoteModel,
    ) -> Result<NoteModel, StoreError> {
        unsupported(
            "note type creation is not supported by this store".to_owned(),
        )
    }

    /// Same field count: field i keeps field i's text, so a rename keeps every note.
    /// A count change matches fields by name; unmatched fields start empty.
    fn update_model(&mut self, _model: &NoteModel) -> Result<(), StoreError> {
        unsupported(
            "note type updates are not supported by this store".to_owned(),
        )
    }

    fn remove_model(&mut self, _id: Id) -> Result<(), StoreError> {
        unsupported(
            "note type deletion is not supported by this store".to_owned(),
        )
    }

    fn find_cards(&self, query: &str) -> Result<Vec<Id>, StoreError>;
    fn browse_cards(&self, query: &str) -> Result<Vec<BrowseCard>, StoreError>;

    /// `note_id` names the note whose siblings the balancer should avoid.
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

    fn deck_cards(&self, _deck_id: Id) -> Result<Vec<Card>, StoreError> {
        Ok(Vec::new())
    }

    /// Anki's collapseTime window in seconds; no config means 1200.
    fn learn_ahead_secs(&self) -> Result<i64, StoreError> {
        Ok(1200)
    }

    fn anki_config(&self) -> Result<AnkiConfig, StoreError> {
        Ok(AnkiConfig::default())
    }

    fn set_rollover(&mut self, hour: u8) -> Result<(), StoreError> {
        unsupported(format!("set_rollover is not supported for hour {hour}"))
    }

    /// Without deck presets, return Unsupported; callers fall back to Anki's defaults.
    fn deck_steps(&self, _deck_id: Id) -> Result<DeckSteps, StoreError> {
        unsupported("deck steps are not supported by this store".to_owned())
    }

    /// No saved weights means Anki's defaults; no preset metadata returns None.
    fn deck_fsrs_config(
        &self,
        _deck_id: Id,
    ) -> Result<Option<DeckFsrsConfig>, StoreError> {
        Ok(None)
    }

    fn max_taken_secs(&self, _deck_id: Id) -> Result<u32, StoreError> {
        Ok(60)
    }

    /// In thousandths, or None without a preset.
    fn initial_ease(&self, _deck_id: Id) -> Result<Option<u32>, StoreError> {
        Ok(None)
    }

    fn desired_retention(
        &self,
        _deck_id: Id,
    ) -> Result<Option<f32>, StoreError> {
        Ok(None)
    }

    /// Missing cards and notes are skipped.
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

    fn load_balancer_enabled(&self) -> Result<bool, StoreError> {
        Ok(true)
    }

    fn fsrs_enabled(&self) -> Result<bool, StoreError> {
        Ok(true)
    }

    fn collection_warnings(&self) -> Result<Vec<String>, StoreError> {
        Ok(Vec::new())
    }

    fn deck_settings(
        &self,
        _deck_id: Id,
    ) -> Result<Option<DeckSettings>, StoreError> {
        Ok(None)
    }

    fn write_deck_settings(
        &mut self,
        _deck_id: Id,
        _settings: &DeckSettings,
    ) -> Result<(), StoreError> {
        unsupported("deck settings are not supported by this store".to_owned())
    }

    fn reschedule_deck(
        &mut self,
        _deck_id: Id,
        _settings: &Settings,
    ) -> Result<usize, StoreError> {
        unsupported("rescheduling is not supported by this store")
    }

    fn deck_presets(&self) -> Result<Vec<DeckPreset>, StoreError> {
        Ok(Vec::new())
    }

    fn preset_for_deck(
        &self,
        _deck_id: Id,
    ) -> Result<Option<DeckPreset>, StoreError> {
        Ok(None)
    }
    fn exam_plans(&self) -> Result<Vec<ExamPlan>, StoreError> {
        Ok(Vec::new())
    }

    fn write_exam_plan(&mut self, _plan: &ExamPlan) -> Result<(), StoreError> {
        unsupported("exam plans are not supported by this store".to_owned())
    }

    fn delete_exam_plan(&mut self, _deck: Id) -> Result<bool, StoreError> {
        Ok(false)
    }

    fn exam_status(
        &self,
        _now_secs: i64,
    ) -> Result<Vec<ExamStatus>, StoreError> {
        Ok(Vec::new())
    }

    fn exam_preview(
        &self,
        _plan: &ExamPlan,
        _now_secs: i64,
    ) -> Result<ExamStatus, StoreError> {
        unsupported("exam plans are not supported by this store".to_owned())
    }

    fn write_preset(&mut self, preset: &DeckPreset) -> Result<(), StoreError> {
        unsupported(format!(
            "write_preset is not supported for preset {}",
            preset.id
        ))
    }

    /// In Unix seconds.
    fn last_review_secs(
        &self,
        _card_id: Id,
    ) -> Result<Option<i64>, StoreError> {
        Ok(None)
    }

    fn card(&self, id: Id) -> Result<Option<Card>, StoreError>;

    fn note(&self, id: Id) -> Result<Option<Note>, StoreError>;
    /// Tag names match without case.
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

    fn add_note(&mut self, note: &NewNote) -> Result<Vec<Id>, StoreError>;

    /// Stores without scoped checks fall back to `add_note`.
    fn add_note_with_options(
        &mut self,
        note: &NewNote,
        _options: &AddNoteOptions,
    ) -> Result<Vec<Id>, StoreError> {
        self.add_note(note)
    }

    /// Every card moves to `deck_id`. A new note type keeps cards at ordinals it still
    /// produces, drops the rest, and adds the ordinals it asks for.
    fn update_note(
        &mut self,
        _note: &Note,
        _deck_id: Id,
    ) -> Result<(), StoreError> {
        unsupported("update_note is not supported by this store".to_owned())
    }

    /// Cards stay in the decks they are in (unlike `update_note`). Returns the cards dropped.
    fn update_note_type(
        &mut self,
        _note: &Note,
    ) -> Result<Vec<Id>, StoreError> {
        unsupported(
            "update_note_type is not supported by this store".to_owned(),
        )
    }

    /// Last rated review time in Unix seconds per card, skipping manual, rescheduled,
    /// and cramming rows. Cards with no rated row are absent.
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
        unsupported("edit_note_tags is not supported by this store".to_owned())
    }

    /// Restores at the day rollover, or through `unbury_cards`.
    fn bury_cards(&mut self, _ids: &[Id]) -> Result<usize, StoreError> {
        unsupported("bury_cards is not supported by this store".to_owned())
    }

    fn unbury_cards(&mut self, _ids: &[Id]) -> Result<usize, StoreError> {
        unsupported("unbury_cards is not supported by this store".to_owned())
    }

    /// Rep and lapse counts stay unless `reset_counts` clears them.
    fn forget_cards(
        &mut self,
        _ids: &[Id],
        _reset_counts: bool,
    ) -> Result<usize, StoreError> {
        unsupported("forget_cards is not supported by this store")
    }

    fn reschedule_cards(
        &mut self,
        _ids: &[Id],
        _interval_days: i32,
    ) -> Result<usize, StoreError> {
        unsupported("reschedule_cards is not supported by this store")
    }

    /// `due_day` is an Anki day number. Review cards keep their interval.
    fn set_due_cards(
        &mut self,
        _ids: &[Id],
        _due_day: i64,
    ) -> Result<usize, StoreError> {
        unsupported("set_due_cards is not supported by this store")
    }

    /// Newest first; stores without a history return an empty list.
    fn card_history(
        &self,
        _card_id: Id,
        _limit: usize,
    ) -> Result<Vec<RevLog>, StoreError> {
        Ok(Vec::new())
    }

    /// Newest first per card.
    fn card_histories(
        &self,
        ids: &[Id],
        limit_per_card: usize,
    ) -> Result<HashMap<Id, Vec<RevLog>>, StoreError> {
        let mut histories = HashMap::new();
        for id in ids {
            let _ =
                histories.insert(*id, self.card_history(*id, limit_per_card)?);
        }
        Ok(histories)
    }

    #[expect(
        clippy::excessive_nesting,
        reason = "the default read loops ids and skips cards with no rated row"
    )]
    fn last_reviews(&self, ids: &[Id]) -> Result<HashMap<Id, i64>, StoreError> {
        let mut reviews = HashMap::new();
        for id in ids {
            let Some(secs) = self.last_review_secs(*id)? else {
                continue;
            };
            let _ = reviews.insert(*id, secs);
        }
        Ok(reviews)
    }

    fn remove_card(&mut self, id: Id) -> Result<(), StoreError> {
        unsupported(format!("remove_card is not supported for card {id}"))
    }

    /// Returns what was deleted so `restore_removed` can put it back with ids and scheduling.
    fn remove_cards(
        &mut self,
        _ids: &[Id],
    ) -> Result<RemovedCards, StoreError> {
        unsupported("remove_cards is not supported by this store")
    }

    /// Notes still in the collection are left as they are; the removal's graves are dropped.
    fn restore_removed(
        &mut self,
        _removed: &RemovedCards,
    ) -> Result<(), StoreError> {
        unsupported("restore_removed is not supported by this store")
    }

    /// Persists the card and its log entry atomically.
    fn apply_review(
        &mut self,
        decision: &ReviewDecision,
    ) -> Result<Id, StoreError>;

    /// Rejected when the card's stored mod or usn moved since it was read.
    fn update_card(
        &mut self,
        card: &Card,
        now_secs: i64,
    ) -> Result<(), StoreError> {
        let _ = (card, now_secs);
        unsupported("update_card is not supported by this store".to_owned())
    }

    /// Rejected when the card's stored mod or usn moved since it was read.
    fn suspend_card(&mut self, card: &Card) -> Result<(), StoreError> {
        unsupported(format!(
            "suspend_card is not supported for card {}",
            card.id
        ))
    }

    /// Rejected when the card's stored mod or usn moved since it was read.
    fn bury_card(&mut self, card: &Card) -> Result<(), StoreError> {
        unsupported(format!("bury_card is not supported for card {}", card.id))
    }

    /// Returns Ok(false) when the log is already gone, so a retried undo is not an error.
    fn undo_review(
        &mut self,
        before: &Card,
        _revlog_id: Id,
    ) -> Result<bool, StoreError> {
        unsupported(format!(
            "undo_review is not supported for card {}",
            before.id
        ))
    }

    /// Ordered by card, then log id.
    fn review_history(&self) -> Result<Vec<RevLog>, StoreError> {
        unsupported("review_history is not supported by this store".to_owned())
    }
    fn review_count_since(&self, cutoff_ms: i64) -> Result<u32, StoreError> {
        let count = self
            .review_history()?
            .iter()
            .filter(|log| log.id > cutoff_ms)
            .count();
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// First entry is today, counted under today's remaining daily limits like
    /// the capped deck stats, overdue included. Later entries count scheduled
    /// cards by due day. New cards have no scheduled day, so they only appear
    /// today.
    fn due_forecast(
        &self,
        _days: usize,
        _now_secs: i64,
    ) -> Result<DueForecast, StoreError> {
        unsupported("due_forecast is not supported by this store".to_owned())
    }

    fn stats(
        &self,
        deck_id: Option<Id>,
        now_secs: i64,
    ) -> Result<DeckStats, StoreError>;

    fn deck_stats(&self, _now_secs: i64) -> Result<DeckTotals, StoreError> {
        unsupported("deck_stats is not supported by this store".to_owned())
    }
    fn begin_session(&self) -> Result<(), StoreError> {
        Ok(())
    }

    fn end_session(&self) {}

    /// In seconds.
    fn collection_modified(&self) -> Result<i64, StoreError>;

    /// In Unix seconds.
    fn collection_created(&self) -> Result<i64, StoreError>;

    fn timing(&self, now_secs: i64) -> Result<Timing, StoreError> {
        Ok(Timing::v1(now_secs, self.collection_created()?))
    }

    /// Seconds west of UTC at `now_secs`.
    fn local_utc_offset(&self, _now_secs: i64) -> Result<i32, StoreError> {
        Ok(0)
    }
}
