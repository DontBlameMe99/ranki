#![cfg_attr(
    not(test),
    forbid(
        unsafe_code,
        unused_imports,
        dead_code,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::shadow_reuse,
        clippy::todo,
        clippy::unimplemented,
        clippy::dbg_macro,
        clippy::undocumented_unsafe_blocks,
        clippy::indexing_slicing,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::cast_precision_loss,
        clippy::arithmetic_side_effects,
        clippy::multiple_unsafe_ops_per_block,
        clippy::wildcard_imports,
        clippy::enum_glob_use,
        clippy::unused_result_ok,
        clippy::allow_attributes,
        clippy::missing_panics_doc,
        clippy::unsafe_derive_deserialize,
        clippy::cast_ptr_alignment,
        clippy::result_unit_err,
        clippy::or_fun_call,
        clippy::expect_fun_call,
        clippy::cast_lossless,
        clippy::vec_resize_to_zero,
        clippy::clone_on_ref_ptr,
        clippy::rc_buffer,
        clippy::arc_with_non_send_sync,
        clippy::wildcard_enum_match_arm,
        clippy::match_same_arms,
        clippy::single_match_else,
        clippy::missing_const_for_fn,
        clippy::redundant_pub_crate,
        clippy::option_if_let_else,
        clippy::needless_pass_by_ref_mut,
        clippy::integer_division,
        clippy::use_self,
        clippy::redundant_clone,
        clippy::collapsible_if,
        clippy::excessive_nesting,
        clippy::explicit_auto_deref,
        clippy::explicit_iter_loop,
        clippy::float_cmp,
        clippy::fn_params_excessive_bools,
        clippy::manual_pattern_char_comparison,
        clippy::needless_borrow,
        clippy::needless_pass_by_value,
        clippy::redundant_closure,
        clippy::semicolon_if_nothing_returned,
        clippy::struct_excessive_bools,
        clippy::struct_field_names,
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::type_complexity,
        clippy::unnecessary_wraps,
        clippy::unused_async_trait_impl,
        clippy::unused_self,
        clippy::useless_conversion
    )
)]
mod card;
#[path = "base/clock.rs"]
mod clock;
pub mod cloze;
pub mod config;
#[path = "base/deck.rs"]
mod deck;
pub mod exam;
#[path = "base/filtered.rs"]
mod filtered;
#[path = "base/id.rs"]
mod id;
#[path = "base/image_occlusion.rs"]
pub mod image_occlusion;
#[path = "base/media.rs"]
pub mod media;
mod note;
#[doc(hidden)]
pub mod num;
#[path = "base/occlusion.rs"]
pub mod occlusion;
pub mod options;
#[path = "base/raw.rs"]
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
pub use occlusion::ImageOcclusionDraft;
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
pub use store::DueCardsQuery;
pub use store::DueForecast;
pub use store::DuplicateDeck;
pub use store::DuplicateScope;
pub use store::RemovedCards;
pub use store::StoreError;
pub use store::TagEdit;
pub use store::TagUsage;
pub use timing::SchedulerClock;
pub use timing::Timing;

pub type Id = i64;

pub const FIELD_SEPARATOR: char = '\u{001f}';
pub const DEFAULT_DECK_ID: Id = 1;
pub const DEFAULT_MODEL_ID: Id = 1;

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
