use ranki_model::{Id, Rating};

use crate::statistics::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetAside {
    Suspend,
    Bury,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiAction {
    Reveal,
    Space,
    Grade(Rating),
    SetAside(SetAside),
    Retry,
    RetryStatistics,
    SetStatsRange(Range),
    Undo,
    StudyAgain,
    StartStudy,
    StudySelectedDeck,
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
    SetAmoled(bool),
    SetReduceMotion(Option<bool>),
    SetMathSyntax(ranki_model::MathSyntax),
    CreateDeck,
    SaveNote,
    CancelAdd,
    ToggleHelp,
    Confirm,
    CancelDialog,
    NextDeck,
    FocusSearch,
    ClearBrowseSearch,
    BrowseUp,
    BrowseDown,
    SyncNow,
    ToggleAutoSync,
}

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
    RescheduleDeck {
        deck: Id,
    },
}
