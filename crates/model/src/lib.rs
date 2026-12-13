//! Data model shared by storage, scheduling, import/export and the UI.
//!
//! Field names and numeric values mirror Anki's `collection.anki2` schema so
//! records can be read and written without conversion loss.

mod card;
mod clock;
pub mod cloze;
pub mod config;
mod deck;
pub mod exam;
mod filtered;
mod id;
pub mod image_occlusion;
pub mod media;
mod note;
pub mod occlusion;
pub mod options;
pub mod raw;
mod review;
pub mod stock;
mod store;
pub mod template;
mod timing;

pub use card::Card;
pub use card::CardQueue;
pub use card::CardType;
pub use card::CardWithNote;
pub use card::restored_queue;
pub use clock::{ClockError, now_ms, now_secs, unix_duration};
pub use cloze::cloze_markers;
pub use cloze::cloze_ordinal;
pub use cloze::cloze_ordinals;
pub use config::{
    Config, DataPaths, DefaultsConfig, MathSyntax, SchedulerConfig, Settings,
    Shortcuts, StudyConfig, SyncConfig, SyncSettings, ThemeChoice, UiConfig,
    UiState, read_sync_key, valid_sync_key,
};
pub use deck::Deck;
pub use deck::DeckFsrsConfig;
pub use deck::DeckStats;
pub use deck::DeckSteps;
pub use deck::DeckTotals;
pub use deck::LoadBalance;
pub use deck::LoadBalanceDay;
pub use exam::{
    AFTERMATH_DAYS, AFTERMATH_NEW_LIMIT, EXAM_PLANS_KEY, ExamDeckState,
    ExamPhase, ExamPlan, ExamPlanRejection, ExamStatus, MAX_NEW_PER_DAY,
    Projection, ProjectionRow, Shortfall,
};
pub use filtered::FilteredDeck;
pub use filtered::FilteredOrder;
pub use filtered::FilteredSearchTerm;
pub use id::next_id;
pub use image_occlusion::parse_image_occlusion_field;
pub use note::CardTemplate;
pub use note::NewNote;
pub use note::Note;
pub use note::NoteKind;
pub use note::NoteModel;
pub use options::{
    AnkiConfig, DayLimit, DeckCommon, DeckKind, DeckOverrides, DeckPreset,
    DeckSettings, EffectiveDeck, LeechAction,
};
pub use options::{MAX_STEP_MINUTES, format_steps, parse_steps};
pub use raw::decode_hex;
pub use raw::encode_hex;
pub use review::AppliedReview;
pub use review::Rating;
pub use review::RevLog;
pub use review::RevLogKind;
pub use review::ReviewDecision;
pub use review::review_streak;
pub use stock::StockModelKind;
pub use stock::stock_models;
pub use store::AddNoteOptions;
pub use store::BrowseCard;
pub use store::DueForecast;
pub use store::DuplicateScope;
pub use store::RemovedCards;
pub use store::Store;
pub use store::StoreError;
pub use store::TagUsage;
pub use timing::Timing;

/// Anki identifiers are 64-bit integers.
pub type Id = i64;

/// Separator between note fields in `notes.flds`.
pub const FIELD_SEPARATOR: char = '\u{001f}';
pub const DEFAULT_DECK_ID: Id = 1;
pub const DEFAULT_MODEL_ID: Id = 1;

/// The code `table` gives `value`, or `fallback` when it is not listed.
pub(crate) fn code_of<T, C>(table: &[(T, C)], value: T, fallback: C) -> C
where
    T: PartialEq + Copy,
    C: Copy,
{
    for &(listed, code) in table {
        if listed == value {
            return code;
        }
    }
    fallback
}

/// The variant `table` gives `code`, or `fallback` when it is not listed.
pub(crate) fn enum_of<T, C>(table: &[(T, C)], code: C, fallback: T) -> T
where
    T: Copy,
    C: PartialEq + Copy,
{
    for &(listed, listed_code) in table {
        if listed_code == code {
            return listed;
        }
    }
    fallback
}
