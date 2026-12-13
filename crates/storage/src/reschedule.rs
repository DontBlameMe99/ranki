//! Rescheduling a deck subtree after retention or weight changes.
//!
//! Each review card with memory state gets a due recomputed from its last
//! review under its deck preset. Changed cards are written with a
//! Rescheduled log entry in one transaction. Deck counters stay untouched,
//! because a rescheduled card remains a review card.

use crate::records::insert_revlog_row;
use ranki_model::Id;
use ranki_model::Settings;
use ranki_model::Store as _;
use ranki_model::StoreError;

use crate::Collection;
use crate::anki;
use crate::answers::write_card_row;
use crate::col::update_col;
use crate::conn::backend;
use crate::ids::fresh_revlog_id;

impl Collection {
    /// Reschedules every card in a deck subtree that gains a new due.
    ///
    /// Returns how many cards changed.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the collection or its cards cannot be
    /// read or written.
    pub fn reschedule_deck_cards(
        &mut self,
        deck_id: Id,
        settings: &Settings,
    ) -> Result<usize, StoreError> {
        let now = anki::now_secs()?;
        let timing = self.timing(now)?;
        let cards = self.deck_cards(deck_id)?;
        let base = ranki_core::from_settings(settings);
        let mut decisions = Vec::new();
        for card in &cards {
            if let Some(decision) =
                ranki_core::reschedule_card(&base, self, card, &timing)
            {
                decisions.push(decision);
            }
        }
        if decisions.is_empty() {
            return Ok(0);
        }
        let transaction = self.conn.transaction().map_err(backend)?;
        for decision in &decisions {
            write_card_row(
                &transaction,
                &decision.card,
                decision.card.modified,
                -1,
            )?;
            let log = &decision.revlog;
            let log_id = fresh_revlog_id(&transaction, log.id)?;
            insert_revlog_row(&transaction, log_id, log.card_id, log.usn, log)?;
        }
        let _ = update_col(&transaction, false)?;
        transaction.commit().map_err(backend)?;
        Ok(decisions.len())
    }
}
