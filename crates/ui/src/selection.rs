//! Selection: the items a list highlights, and the click that set them.

use rune::Mods;

/// The selected items of a list. The last plain or toggled click is the
/// anchor: it owns the detail panel and the range a Shift-click extends from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection<T> {
    anchor: Option<T>,
    items: Vec<T>,
}

impl<T> Default for Selection<T> {
    fn default() -> Self {
        Self {
            anchor: None,
            items: Vec::new(),
        }
    }
}

impl<T: PartialEq + Clone> Selection<T> {
    pub fn items(&self) -> &[T] {
        &self.items
    }

    /// The item a single-click detail panel follows.
    pub const fn primary(&self) -> Option<&T> {
        self.anchor.as_ref()
    }

    pub const fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn contains(&self, item: &T) -> bool {
        self.items.contains(item)
    }

    /// Selects `item` alone and makes it the anchor.
    pub fn select(&mut self, item: T) {
        self.items.clear();
        self.items.push(item.clone());
        self.anchor = Some(item);
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.anchor = None;
    }

    /// Keeps the items `keep` accepts, and moves the anchor to one that stays.
    pub fn retain(&mut self, keep: impl Fn(&T) -> bool) {
        self.items.retain(|item| keep(item));
        if self.anchor.as_ref().is_some_and(|anchor| !keep(anchor)) {
            self.anchor = self.items.last().cloned();
        }
    }

    /// Applies a click on `item`, reading `order` as the item order on screen:
    /// Shift selects the range from the anchor, Ctrl or Cmd toggles, and a
    /// plain click selects the item alone.
    #[expect(
        clippy::too_many_arguments,
        reason = "the click needs the item, the on-screen order, and its modifiers"
    )]
    pub fn click(&mut self, item: T, order: &[T], mods: Mods) {
        if mods.shift {
            self.extend(item, order);
        } else if mods.cmd || mods.ctrl {
            self.toggle(item);
        } else {
            self.select(item);
        }
    }

    /// Toggles `item` in the selection, as a Ctrl or Cmd click does. An item
    /// toggled in becomes the anchor. Toggling the anchor out moves the anchor
    /// to the last item that stays.
    pub fn toggle(&mut self, item: T) {
        let Some(index) = self.items.iter().position(|held| *held == item)
        else {
            self.items.push(item.clone());
            self.anchor = Some(item);
            return;
        };
        let _ = self.items.remove(index);
        if self.anchor.as_ref() == Some(&item) {
            self.anchor = self.items.last().cloned();
        }
    }

    fn extend(&mut self, item: T, order: &[T]) {
        let positions = self.anchor.as_ref().and_then(|anchor| {
            let from = order.iter().position(|held| held == anchor)?;
            let to = order.iter().position(|held| *held == item)?;
            Some((from.min(to), from.max(to)))
        });
        let Some((start, end)) = positions else {
            self.select(item);
            return;
        };
        let Some(range) = order.get(start..=end) else {
            return;
        };
        self.items = range.to_vec();
    }
}

#[cfg(test)]
mod tests {
    use super::Selection;

    #[test]
    fn toggle_adds_and_removes_around_the_anchor() {
        let mut selection = Selection::default();
        selection.toggle(1);
        selection.toggle(2);
        assert_eq!(selection.items(), &[1, 2]);
        assert_eq!(selection.primary(), Some(&2));
        selection.toggle(2);
        assert_eq!(selection.items(), &[1]);
        assert_eq!(selection.primary(), Some(&1));
        selection.toggle(1);
        assert!(selection.is_empty());
        assert_eq!(selection.primary(), None);
    }
}
