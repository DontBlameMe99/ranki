//! Tags screen state: the tag list, the search, and the one dialog.

use ranki_model::TagUsage;
use rune::TextEdit;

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

/// Everything the tags screen draws.
#[derive(Default)]
pub struct State {
    pub search: TextEdit,
    /// Every tag with the notes that carry it, in the store's order.
    pub tags: Vec<TagUsage>,
    /// Why the collection could not be read, shown inside the screen.
    pub error: Option<String>,
    pub dialog: Option<Dialog>,
    /// A scratch editor the view's accessor returns when a stale frame still
    /// asks for one after the dialog closed.
    pub fallback: TextEdit,
}

impl State {
    /// The tags the search lets through, keeping the store's order.
    #[must_use]
    pub fn visible(&self) -> Vec<&TagUsage> {
        let query = self.search.text.trim();
        self.tags
            .iter()
            .filter(|tag| matches(query, &tag.name))
            .collect()
    }
}

/// Whether a tag answers a search, ignoring case.
///
/// A part of a nested name counts on its own, so `verb` finds
/// `language::verbs`: the whole name holds every part it is made of.
#[must_use]
pub fn matches(query: &str, tag: &str) -> bool {
    let needle = query.to_lowercase();
    needle.is_empty() || tag.to_lowercase().contains(&needle)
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
