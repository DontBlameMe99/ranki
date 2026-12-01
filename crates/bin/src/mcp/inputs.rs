//! Tool input schemas, their defaults, and validation of the values they carry.

use std::path::Component;
use std::path::Path;
use std::path::PathBuf;

use ranki_model::Id;
use ranki_model::Rating;
use ranki_model::Store;
use ranki_model::config::MAX_LIMIT;
use ranki_storage::Collection;
use rmcp::ErrorData;
use rmcp::schemars;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

use crate::CliResult;
use crate::mcp::error::ToolError;
use crate::mcp::error::invalid;
use crate::store;

const MAX_DUE_LIMIT: usize = 200;
const MAX_BATCH_IDS: usize = 200;
pub(super) const MAX_ELAPSED_MS: u64 = 4_294_967_295;
const MAX_OFFSET: usize = 100_000;

pub(super) fn now_or_default(now_secs: Option<i64>) -> CliResult<i64> {
    now_secs.map_or_else(store::now_secs, Ok)
}

pub(super) fn require_confirm(confirm: bool) -> Result<(), ToolError> {
    if !confirm {
        return Err(ToolError::call(
            "this tool requires confirm: true to make changes",
        ));
    }
    Ok(())
}

pub(super) fn validate_limit(limit: usize) -> Result<usize, ErrorData> {
    if limit == 0 || limit > MAX_DUE_LIMIT {
        return Err(invalid("limit must be between 1 and 200"));
    }
    Ok(limit)
}

pub(super) fn validate_query(query: &str) -> Result<(), ErrorData> {
    if query.trim().is_empty() {
        return Err(invalid("query must not be empty"));
    }
    Ok(())
}

pub(super) fn validate_fields(fields: &[String]) -> Result<(), ErrorData> {
    if fields.is_empty()
        || fields.first().is_none_or(|first| first.trim().is_empty())
    {
        return Err(invalid("first field must not be empty"));
    }
    Ok(())
}

pub(super) fn validate_card_ids(ids: &[Id]) -> Result<(), ErrorData> {
    if ids.is_empty() || ids.len() > MAX_BATCH_IDS {
        return Err(invalid("card_ids must contain between 1 and 200 ids"));
    }
    Ok(())
}

pub(super) fn validate_due_offset(offset: usize) -> Result<usize, ErrorData> {
    if offset > MAX_OFFSET {
        return Err(invalid(format!(
            "offset must be between 0 and {MAX_OFFSET}"
        )));
    }
    Ok(offset)
}

pub(super) fn page_items<T>(
    items: Vec<T>,
    offset: usize,
    limit: usize,
) -> (Vec<T>, Option<usize>, bool) {
    let total = items.len();
    let start = offset.min(total);
    let end = start.saturating_add(limit).min(total);
    let has_more = end < total;
    (
        items.into_iter().skip(start).take(limit).collect(),
        has_more.then_some(end),
        has_more,
    )
}

pub(super) fn validate_deck_id(
    store: &Collection,
    id: Id,
) -> Result<(), ToolError> {
    if store.deck_list()?.iter().any(|deck| deck.id == id) {
        Ok(())
    } else {
        Err(ranki_model::StoreError::NotFound(format!("deck {id}")).into())
    }
}

pub(super) fn resolve_model_id(
    store: &mut Collection,
    model_id: Option<Id>,
    model_name: Option<&str>,
) -> Result<Id, ToolError> {
    match (model_id, model_name) {
        (Some(id), None) => Ok(id),
        (None, Some(name)) => {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(invalid("model_name must not be empty").into());
            }
            let models = store.models()?;
            if let Some(model) = models
                .iter()
                .find(|model| model.name.eq_ignore_ascii_case(trimmed))
            {
                return Ok(model.id);
            }
            let kind = ranki_model::StockModelKind::from_name(trimmed)
                .ok_or_else(|| {
                    ToolError::call(format!("unknown note type: {trimmed}"))
                })?;
            Ok(store.ensure_model(kind)?.id)
        }
        (Some(_), Some(_)) => {
            Err(invalid("use either model_id or model_name, not both").into())
        }
        (None, None) => {
            Err(invalid("model_id or model_name is required").into())
        }
    }
}

pub(super) fn resolve_deck_id(
    store: &Collection,
    deck_id: Option<Id>,
    deck_name: Option<&str>,
) -> Result<Option<Id>, ToolError> {
    match (deck_id, deck_name) {
        (Some(id), None) => Ok(Some(id)),
        (None, Some(name)) => {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(invalid("deck_name must not be empty").into());
            }
            let decks = store.deck_list()?;
            let deck = decks
                .iter()
                .find(|deck| deck.name.eq_ignore_ascii_case(trimmed))
                .ok_or_else(|| {
                    ToolError::call(format!("deck not found: {trimmed}"))
                })?;
            Ok(Some(deck.id))
        }
        (Some(_), Some(_)) => {
            Err(invalid("use either deck_id or deck_name, not both").into())
        }
        (None, None) => Ok(None),
    }
}

pub(super) fn validate_deck_name(name: &str) -> Result<&str, ErrorData> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.split("::").any(|part| part.trim().is_empty())
    {
        return Err(invalid("invalid deck name"));
    }
    Ok(trimmed)
}

pub(super) fn validate_daily_limit(limit: u32) -> Result<u32, ErrorData> {
    if limit > MAX_LIMIT {
        return Err(invalid(format!(
            "limit must be between 0 and {MAX_LIMIT}"
        )));
    }
    Ok(limit)
}

pub(super) fn validate_rollover(hour: u8) -> Result<u8, ErrorData> {
    if hour > 23 {
        return Err(invalid("rollover hour must be between 0 and 23"));
    }
    Ok(hour)
}

pub(super) fn validate_path(raw: &str) -> Result<PathBuf, ErrorData> {
    let path = Path::new(raw);
    if raw.is_empty() || !path.is_relative() {
        return Err(invalid(
            "path must be a relative path inside the collection directory",
        ));
    }
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => result.push(part),
            Component::Prefix(_)
            | Component::RootDir
            | Component::CurDir
            | Component::ParentDir => {
                return Err(invalid("path must not contain '.' or '..'"));
            }
        }
    }
    if result.file_name().is_none() {
        return Err(invalid("path must name a file"));
    }
    Ok(result)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ListDecksInput {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct GetDeckConfigInput {
    #[schemars(description = "Id of the deck whose limits to read")]
    pub(super) deck_id: Option<Id>,
    #[schemars(description = "Name of the deck whose limits to read")]
    pub(super) deck_name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SetDeckConfigInput {
    #[schemars(description = "Id of the deck whose limits to write")]
    pub(super) deck_id: Option<Id>,
    #[schemars(description = "Name of the deck whose limits to write")]
    pub(super) deck_name: Option<String>,
    #[schemars(description = "New cards per day, 0 to 9999")]
    pub(super) new_per_day: Option<u32>,
    #[schemars(description = "Reviews per day, 0 to 9999")]
    pub(super) reviews_per_day: Option<u32>,
    #[schemars(description = "Set true to apply the change")]
    #[schemars(extend("const" = true))]
    pub(super) confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct GetRolloverInput {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SetRolloverInput {
    #[schemars(description = "Hour from 0 to 23 when a new Anki day starts")]
    pub(super) hour: u8,
    #[schemars(description = "Set true to apply the change")]
    #[schemars(extend("const" = true))]
    pub(super) confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct CreateDeckInput {
    #[schemars(
        description = "Deck name, with :: between parent and child decks"
    )]
    #[schemars(length(min = 1))]
    pub(super) name: String,
    #[schemars(description = "Set true to apply the change")]
    #[schemars(extend("const" = true))]
    pub(super) confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct RenameDeckInput {
    #[schemars(description = "Id of the deck to rename")]
    pub(super) id: Id,
    #[schemars(description = "New deck name, with :: between name parts")]
    #[schemars(length(min = 1))]
    pub(super) name: String,
    #[schemars(description = "Set true to apply the change")]
    #[schemars(extend("const" = true))]
    pub(super) confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct RemoveDeckInput {
    #[schemars(description = "Id of the deck to remove")]
    pub(super) id: Id,
    #[schemars(description = "Set true to apply the change")]
    #[schemars(extend("const" = true))]
    pub(super) confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct DueCardsInput {
    #[schemars(description = "Limit results to this deck and its subdecks")]
    pub(super) deck_id: Option<Id>,
    #[schemars(description = "Maximum cards to return")]
    #[schemars(range(min = 1, max = 200))]
    #[serde(default = "default_limit")]
    pub(super) limit: usize,
    #[schemars(description = "Skip this many cards; at most 100000")]
    #[schemars(range(min = 0, max = 100_000))]
    #[serde(default)]
    pub(super) offset: usize,
    #[schemars(description = "Unix seconds; defaults to server clock")]
    pub(super) now_secs: Option<i64>,
    #[schemars(
        description = "Include each card's note text; set false for cards only"
    )]
    #[schemars(extend("default" = true))]
    #[serde(default = "default_include_notes")]
    pub(super) include_notes: bool,
}

const fn default_limit() -> usize {
    20
}

const fn default_include_notes() -> bool {
    true
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct FindCardsInput {
    #[schemars(description = "Anki-style search query")]
    #[schemars(length(min = 1))]
    pub(super) query: String,
    #[schemars(description = "Maximum ids to return")]
    #[schemars(range(min = 1, max = 200))]
    #[serde(default = "default_limit")]
    pub(super) limit: usize,
    #[schemars(description = "Skip this many matches")]
    #[serde(default)]
    pub(super) offset: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct GetCardInput {
    #[schemars(description = "Id of the card to read")]
    pub(super) id: Id,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct GetCardsInput {
    #[schemars(description = "Card ids to read at once, up to 200")]
    #[schemars(length(min = 1, max = 200))]
    pub(super) card_ids: Vec<Id>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct GetNoteInput {
    #[schemars(description = "Id of the note to read")]
    pub(super) id: Id,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AddNoteInput {
    #[schemars(
        description = "Id of an installed note type; use this or model_name"
    )]
    pub(super) model_id: Option<Id>,
    #[schemars(
        description = "Installed or stock note type name; use this or model_id"
    )]
    pub(super) model_name: Option<String>,
    #[schemars(description = "Id of the target deck; use this or deck_name")]
    pub(super) deck_id: Option<Id>,
    #[schemars(
        description = "Target deck name, matched without case; use this or deck_id"
    )]
    pub(super) deck_name: Option<String>,
    #[schemars(
        description = "Field values in note type order; the first field must not be blank"
    )]
    #[schemars(length(min = 1))]
    pub(super) fields: Vec<String>,
    #[schemars(description = "Tags to attach to the note")]
    #[serde(default)]
    pub(super) tags: Vec<String>,
    #[schemars(description = "Allow a duplicate first field when true")]
    pub(super) allow_duplicate: Option<bool>,
    #[schemars(
        description = "Check duplicates in the collection or only in the deck"
    )]
    pub(super) duplicate_scope: Option<DuplicateScopeInput>,
    #[schemars(description = "When checking a deck, include its subdecks")]
    pub(super) check_children: Option<bool>,
    #[schemars(description = "When checking a deck, ignore the note type")]
    pub(super) check_all_models: Option<bool>,
    #[schemars(description = "Set true to add the note")]
    #[schemars(extend("const" = true))]
    pub(super) confirm: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(super) enum DuplicateScopeInput {
    Collection,
    Deck,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateNoteInput {
    #[schemars(description = "Id of the note to update")]
    pub(super) id: Id,
    #[schemars(
        description = "Reject the edit when the note changed since it was read"
    )]
    pub(super) expected_modified: Option<i64>,
    #[schemars(description = "Replace all field values in note type order")]
    pub(super) fields: Option<Vec<String>>,
    #[schemars(description = "Replace all tags on the note")]
    pub(super) tags: Option<Vec<String>>,
    #[schemars(description = "Id of the replacement note type")]
    pub(super) model_id: Option<Id>,
    #[schemars(
        description = "Name of the replacement installed or stock note type"
    )]
    pub(super) model_name: Option<String>,
    #[schemars(description = "Id of the target deck; use this or deck_name")]
    pub(super) deck_id: Option<Id>,
    #[schemars(
        description = "Target deck name, matched without case; use this or deck_id"
    )]
    pub(super) deck_name: Option<String>,
    #[schemars(description = "Set true to apply the change")]
    #[schemars(extend("const" = true))]
    pub(super) confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AnswerCardInput {
    #[schemars(description = "Id of the card to answer")]
    pub(super) card_id: Id,
    #[schemars(description = "Review rating for this answer")]
    pub(super) rating: RatingInput,
    #[schemars(description = "Time spent on the answer in milliseconds")]
    #[schemars(default, range(min = 0, max = 4_294_967_295_u64))]
    #[serde(default)]
    pub(super) elapsed_ms: u64,
    #[schemars(description = "Unix seconds; defaults to server clock")]
    pub(super) now_secs: Option<i64>,
    #[schemars(description = "Set true to record the review")]
    #[schemars(extend("const" = true))]
    pub(super) confirm: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(super) enum RatingInput {
    Again,
    Hard,
    Good,
    Easy,
}

impl From<RatingInput> for Rating {
    fn from(value: RatingInput) -> Self {
        match value {
            RatingInput::Again => Self::Again,
            RatingInput::Hard => Self::Hard,
            RatingInput::Good => Self::Good,
            RatingInput::Easy => Self::Easy,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct StatsInput {
    #[schemars(description = "Limit counts to this deck and its subdecks")]
    pub(super) deck_id: Option<Id>,
    #[schemars(description = "Unix seconds; defaults to server clock")]
    pub(super) now_secs: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct PackageInput {
    #[schemars(
        description = "Relative package path inside the collection directory"
    )]
    #[schemars(length(min = 1))]
    pub(super) path: String,
    #[schemars(description = "Set true to run the package operation")]
    #[schemars(extend("const" = true))]
    pub(super) confirm: bool,
}
