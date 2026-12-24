use crate::records::RevlogRow;
use ranki_core::Store as _;
use ranki_model::Id;
use ranki_model::Settings;
use ranki_model::StoreError;

use crate::Collection;
use crate::anki;
use crate::col::update_col;
use crate::conn::backend;
use crate::ids::fresh_revlog_id;
use crate::ops::answers::CardStamp;
use crate::ops::answers::write_card_row;

impl Collection {
    pub fn reschedule_deck_cards(
        &mut self,
        deck_id: Id,
        settings: &Settings,
    ) -> Result<usize, StoreError> {
        let now = anki::now_secs()?;
        let timing = self.timing(now)?;
        let cards = self.deck_cards(deck_id)?;
        let base = ranki_core::from_settings(settings);
        let scheduler = ranki_core::StoreScheduler::new(&base, self);
        let decisions: Vec<_> = cards
            .iter()
            .filter_map(|card| scheduler.reschedule(card, &timing))
            .collect();
        if decisions.is_empty() {
            return Ok(0);
        }
        let transaction = self.conn.transaction().map_err(backend)?;
        for decision in &decisions {
            write_card_row(
                &transaction,
                &decision.card,
                CardStamp::new(decision.card.modified, -1),
            )?;
            let log = &decision.revlog;
            let log_id = fresh_revlog_id(&transaction, log.id)?;
            RevlogRow::new(log_id, log.usn, log).insert(&transaction)?;
        }
        let _ = update_col(&transaction, false)?;
        transaction.commit().map_err(backend)?;
        Ok(decisions.len())
    }
}
