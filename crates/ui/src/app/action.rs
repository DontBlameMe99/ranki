//! The actions screens raise, and the destructive ones they confirm.

use ranki_model::{Id, Rating};

use crate::statistics::Range;

/// Takes the focused card out of today's queue until the user undoes it or
/// lets it come back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetAside {
    /// Leaves the card out of every future session until it is unsuspended.
    Suspend,
    /// Hides the card until the next day, as Anki's manual bury does.
    Bury,
}

impl SetAside {
    /// The word a toast uses for this action.
    #[must_use]
    pub const fn verb(self) -> &'static str {
        match self {
            Self::Suspend => "suspend",
            Self::Bury => "bury",
        }
    }
}

/// One user action, routed through [`dispatch`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiAction {
    Reveal,
    Space,
    Grade(Rating),
    SetAside(SetAside),
    Retry,
    RetryStatistics,
    SetStatsRange(Range),
    Reload,
    Undo,
    StudyAgain,
    StudyAhead,
    EndSession,
    OpenDecks,
    OpenStatistics,
    OpenBrowse,
    OpenAdd,
    EditCard,
    OpenSettings,
    OpenNoteTypes,
    OpenTags,
    SetTheme(crate::ThemeChoice),
    SetReduceMotion(Option<bool>),
    SetMathSyntax(ranki_model::MathSyntax),
    CreateDeck,
    SaveNote,
    CancelAdd,
    ToggleHelp,
    Confirm,
    CancelDialog,
    NextDeck,
    FocusDeckSearch,
    ClearBrowseSearch,
    BrowseUp,
    BrowseDown,
    SyncNow,
    ToggleAutoSync,
}

/// Pending destructive action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirmation {
    RemoveDeck {
        id: Id,
        name: String,
    },
    RemoveNoteType {
        ids: Vec<Id>,
        names: Vec<String>,
    },
    RemoveUnusedNoteTypes {
        ids: Vec<Id>,
    },
    RemoveTag {
        names: Vec<String>,
        notes: usize,
        children: usize,
    },
    RemoveUnusedTags {
        tags: usize,
    },
    RemoveCards {
        ids: Vec<Id>,
        front: String,
    },
    Reload,
    /// Returns every shortcut to its default key.
    RestoreShortcuts,
}
