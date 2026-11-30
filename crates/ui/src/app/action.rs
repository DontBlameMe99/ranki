//! The actions screens raise, and the destructive ones they confirm.

use ranki_model::{Id, Rating};

/// One user action, routed through [`dispatch`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiAction {
    Reveal,
    Space,
    Grade(Rating),
    Retry,
    RetryStatistics,
    Reload,
    Undo,
    StudyAgain,
    EndSession,
    OpenDecks,
    OpenStatistics,
    OpenBrowse,
    OpenAdd,
    EditCard,
    OpenSettings,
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
    RemoveDeck { id: Id, name: String },
    RemoveCards { ids: Vec<Id>, front: String },
    Reload,
}
