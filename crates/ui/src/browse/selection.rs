//! Browse selection: which cards the table highlights and the click that set it.

use std::collections::HashSet;

use ranki_model::Id;
use rune::Mods;

/// The selected cards. The last plain or toggled click is the anchor: it owns
/// the preview panel and the range a Shift-click extends from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    anchor: Option<Id>,
    ids: Vec<Id>,
}

impl Selection {
    /// Restores the single card remembered between runs.
    pub fn from_saved(id: Option<Id>) -> Self {
        id.map_or_else(Self::default, |card| Self {
            anchor: Some(card),
            ids: vec![card],
        })
    }

    pub fn ids(&self) -> &[Id] {
        &self.ids
    }

    pub const fn primary(&self) -> Option<Id> {
        self.anchor
    }

    pub fn contains(&self, id: Id) -> bool {
        self.ids.contains(&id)
    }

    /// Selects `id` alone and makes it the anchor.
    pub fn select(&mut self, id: Id) {
        self.ids.clear();
        self.ids.push(id);
        self.anchor = Some(id);
    }

    pub fn clear(&mut self) {
        self.ids.clear();
        self.anchor = None;
    }

    /// Selects every card in `order`, keeping an anchor that stays selected.
    pub fn select_all(&mut self, order: &[Id]) {
        self.ids = order.to_vec();
        if self.anchor.is_none_or(|anchor| !self.contains(anchor)) {
            self.anchor = self.ids.first().copied();
        }
    }

    /// True when every card in `order` is selected.
    pub fn covers(&self, order: &[Id]) -> bool {
        if order.is_empty() || self.ids.len() < order.len() {
            return false;
        }
        let selected = self.ids.iter().copied().collect::<HashSet<_>>();
        order.iter().all(|id| selected.contains(id))
    }

    /// Keeps the cards `keep` accepts, and moves the anchor to one that stays.
    pub fn retain(&mut self, keep: impl Fn(Id) -> bool) {
        self.ids.retain(|id| keep(*id));
        if self.anchor.is_some_and(|anchor| !keep(anchor)) {
            self.anchor = self.ids.last().copied();
        }
    }

    /// Applies a click on `id`, reading `order` as the card order on screen:
    /// Shift selects the range from the anchor, Ctrl or Cmd toggles, and a
    /// plain click selects the card alone.
    #[expect(
        clippy::too_many_arguments,
        reason = "the click needs the card, the on-screen order, and its modifiers"
    )]
    pub fn click(&mut self, id: Id, order: &[Id], mods: Mods) {
        if mods.shift {
            self.extend(id, order);
        } else if mods.cmd || mods.ctrl {
            self.toggle(id);
        } else {
            self.select(id);
        }
    }

    pub(super) fn toggle(&mut self, id: Id) {
        let Some(index) = self.ids.iter().position(|card| *card == id) else {
            self.ids.push(id);
            self.anchor = Some(id);
            return;
        };
        let _ = self.ids.remove(index);
        if self.anchor == Some(id) {
            self.anchor = self.ids.last().copied();
        }
    }

    fn extend(&mut self, id: Id, order: &[Id]) {
        let positions = self.anchor.and_then(|anchor| {
            let from = order.iter().position(|card| *card == anchor)?;
            let to = order.iter().position(|card| *card == id)?;
            Some((from.min(to), from.max(to)))
        });
        let Some((start, end)) = positions else {
            self.select(id);
            return;
        };
        let Some(range) = order.get(start..=end) else {
            return;
        };
        self.ids = range.to_vec();
    }
}
