//! Tags screen state: the tag list, the search, and the one dialog.

use std::cell::{Cell, RefCell};

use ranki_model::TagUsage;
use rune::{PointerPress, TextEdit};

use crate::icons;
use crate::selection::Selection;
/// Whether the dialog adds a tag or renames one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Add,
    /// The stored tag the dialog renames.
    Rename {
        from: String,
    },
}

impl DialogKind {
    /// Key prefix the dialog's panel, name field, and buttons share.
    #[must_use]
    pub const fn prefix(&self) -> &'static str {
        match self {
            Self::Add => "tags-add",
            Self::Rename { .. } => "tags-rename",
        }
    }

    /// The dialog's title.
    #[must_use]
    pub const fn title(&self) -> &'static str {
        match self {
            Self::Add => "Add tag",
            Self::Rename { .. } => "Rename tag",
        }
    }

    /// The mark the dialog's submit button carries.
    #[must_use]
    pub const fn glyph(&self) -> &'static rune::Icon {
        match self {
            Self::Add => &icons::PLUS,
            Self::Rename { .. } => &icons::PENCIL,
        }
    }

    /// The word the dialog's submit button shows.
    #[must_use]
    pub const fn submit(&self) -> &'static str {
        match self {
            Self::Add => "Add",
            Self::Rename { .. } => "Save",
        }
    }
}

/// The add and rename dialog, open while it is `Some`.
pub struct Dialog {
    pub kind: DialogKind,
    pub name: TextEdit,
    pub error: Option<String>,
}

/// The tags a search lets through, as indices into [`State::tags`], with the
/// query and the revision they were filtered from.
#[derive(Default)]
struct Filtered {
    query: String,
    revision: u64,
    indices: Vec<usize>,
}

/// Everything the tags screen draws.
#[derive(Default)]
pub struct State {
    pub search: TextEdit,
    /// Every tag with the notes that carry it, in the store's order.
    pub tags: Vec<TagUsage>,
    /// Why the collection could not be read, shown inside the screen.
    pub error: Option<String>,
    pub dialog: Option<Dialog>,
    /// Where a right click on a row opened its menu.
    pub menu: Option<PointerPress>,
    /// The tags the row menu acts on. A plain click selects one tag, and a
    /// Ctrl or Shift click grows the selection.
    pub selection: Selection<String>,
    /// A scratch editor the view's accessor returns when a stale frame still
    /// asks for one after the dialog closed.
    pub fallback: TextEdit,
    /// Bumped when the list or the visible part of it changes, so a virtual
    /// list rekeys only then.
    revision: Cell<u64>,
    filtered: RefCell<Filtered>,
}

impl State {
    /// How many tags the search lets through, and the version a virtual list
    /// keys its rows against.
    ///
    /// Both come out of one filter, so a caller cannot pair a count with the
    /// version of another. Filtering runs once per query and list revision, so
    /// a frame that changed neither walks the list once rather than once per
    /// row.
    #[must_use]
    pub fn visible(&self) -> (usize, u64) {
        self.filter_if_stale();
        let filtered = self.filtered.borrow();
        (filtered.indices.len(), filtered.revision)
    }

    /// The visible tag the list counts at `index`.
    #[must_use]
    pub fn tag(&self, index: usize) -> Option<&TagUsage> {
        self.filter_if_stale();
        let at = *self.filtered.borrow().indices.get(index)?;
        self.tags.get(at)
    }

    /// The selected tag names the search still shows, so the row menu and its
    /// removal speak for the rows on screen rather than for a name typed away.
    #[must_use]
    pub fn visible_selection(&self) -> Vec<String> {
        if self.selection.is_empty() {
            return Vec::new();
        }
        let needle = self.search.text.trim().to_lowercase();
        self.selection
            .items()
            .iter()
            .filter(|name| matches(&needle, name))
            .cloned()
            .collect()
    }

    /// The visible tag names, in the order the list shows them, so a
    /// Shift-click selects the range between two rows.
    #[must_use]
    pub fn visible_names(&self) -> Vec<String> {
        self.filter_if_stale();
        let filtered = self.filtered.borrow();
        filtered
            .indices
            .iter()
            .filter_map(|at| self.tags.get(*at))
            .map(|tag| tag.name.clone())
            .collect()
    }

    /// Marks the list as changed, so the next frame filters again and the
    /// virtual rows rekey. A caller that writes [`Self::tags`] itself owes it.
    pub fn changed(&self) {
        let revision = self.revision.get().wrapping_add(1);
        self.revision.set(revision);
    }

    fn filter_if_stale(&self) {
        let query = self.search.text.trim();
        let stale = {
            let filtered = self.filtered.borrow();
            filtered.revision != self.revision.get() || filtered.query != query
        };
        if stale {
            self.refilter(query);
        }
    }

    fn refilter(&self, query: &str) {
        let needle = query.to_lowercase();
        let indices = self
            .tags
            .iter()
            .enumerate()
            .filter(|(_, tag)| matches(&needle, &tag.name))
            .map(|(index, _)| index)
            .collect();
        let revision = self.revision.get().wrapping_add(1);
        self.revision.set(revision);
        *self.filtered.borrow_mut() = Filtered {
            query: query.to_owned(),
            revision,
            indices,
        };
    }
}

/// Whether a tag answers a search whose needle is already lowercased.
///
/// A part of a nested name counts on its own, so `verb` finds
/// `language::verbs`: the whole name holds every part it is made of.
#[must_use]
pub fn matches(needle: &str, tag: &str) -> bool {
    needle.is_empty() || tag.to_lowercase().contains(needle)
}

/// Whether `tag` sits under `root`, the root itself excluded.
///
/// `a::b` is a child of `a`, and `ab` is not.
#[must_use]
pub fn is_child_of(tag: &str, root: &str) -> bool {
    tag.get(..root.len())
        .filter(|head| head.eq_ignore_ascii_case(root))
        .and_then(|_| tag.get(root.len()..))
        .is_some_and(|rest| rest.starts_with("::"))
}
