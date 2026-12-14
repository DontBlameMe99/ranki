use std::cell::{Cell, RefCell};

use ranki_model::TagUsage;
use rune::{PointerPress, TextEdit};

use crate::icons;
use crate::selection::Selection;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Add,
    Rename { from: String },
}

impl DialogKind {
    #[must_use]
    pub const fn prefix(&self) -> &'static str {
        match self {
            Self::Add => "tags-add",
            Self::Rename { .. } => "tags-rename",
        }
    }

    #[must_use]
    pub const fn title(&self) -> &'static str {
        match self {
            Self::Add => "Add tag",
            Self::Rename { .. } => "Rename tag",
        }
    }

    #[must_use]
    pub const fn glyph(&self) -> &'static rune::Icon {
        match self {
            Self::Add => &icons::PLUS,
            Self::Rename { .. } => &icons::PENCIL,
        }
    }

    #[must_use]
    pub const fn submit(&self) -> &'static str {
        match self {
            Self::Add => "Add",
            Self::Rename { .. } => "Save",
        }
    }
}

pub struct Dialog {
    pub kind: DialogKind,
    pub name: TextEdit,
    pub error: Option<String>,
}

#[derive(Default)]
struct Filtered {
    query: String,
    revision: u64,
    indices: Vec<usize>,
}

#[derive(Default)]
pub struct State {
    pub search: TextEdit,
    pub tags: Vec<TagUsage>,
    pub error: Option<String>,
    pub dialog: Option<Dialog>,
    pub menu: Option<PointerPress>,
    pub selection: Selection<String>,
    pub fallback: TextEdit,
    revision: Cell<u64>,
    filtered: RefCell<Filtered>,
}

impl State {
    #[must_use]
    pub fn visible(&self) -> (usize, u64) {
        self.filter_if_stale();
        let filtered = self.filtered.borrow();
        (filtered.indices.len(), filtered.revision)
    }

    #[must_use]
    pub fn tag(&self, index: usize) -> Option<&TagUsage> {
        self.filter_if_stale();
        let at = *self.filtered.borrow().indices.get(index)?;
        self.tags.get(at)
    }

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

#[must_use]
pub fn matches(needle: &str, tag: &str) -> bool {
    needle.is_empty() || tag.to_lowercase().contains(needle)
}

#[must_use]
pub fn is_child_of(tag: &str, root: &str) -> bool {
    tag.get(..root.len())
        .filter(|head| head.eq_ignore_ascii_case(root))
        .and_then(|_| tag.get(root.len()..))
        .is_some_and(|rest| rest.starts_with("::"))
}
