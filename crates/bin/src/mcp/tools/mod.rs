//! Tool registry: each tool's schema, annotations, and dispatch.

mod cards;
mod collection;
mod decks;
mod models;
mod notes;
mod package;
mod review;
mod search;
mod stats;

use rmcp::Json;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::tool;
use rmcp::tool_router;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::inputs::AddNoteInput;
use crate::mcp::inputs::AnswerCardInput;
use crate::mcp::inputs::CreateDeckInput;
use crate::mcp::inputs::DueCardsInput;
use crate::mcp::inputs::FindCardsInput;
use crate::mcp::inputs::GetCardInput;
use crate::mcp::inputs::GetCardsInput;
use crate::mcp::inputs::GetDeckConfigInput;
use crate::mcp::inputs::GetNoteInput;
use crate::mcp::inputs::GetRolloverInput;
use crate::mcp::inputs::ListDecksInput;
use crate::mcp::inputs::PackageInput;
use crate::mcp::inputs::RemoveDeckInput;
use crate::mcp::inputs::RenameDeckInput;
use crate::mcp::inputs::SetDeckConfigInput;
use crate::mcp::inputs::SetRolloverInput;
use crate::mcp::inputs::StatsInput;
use crate::mcp::inputs::UpdateNoteInput;
use crate::mcp::views::CardAndNote;
use crate::mcp::views::CardIds;
use crate::mcp::views::CardList;
use crate::mcp::views::DeckConfigView;
use crate::mcp::views::DeckList;
use crate::mcp::views::DeckView;
use crate::mcp::views::DueCards;
use crate::mcp::views::ExportResult;
use crate::mcp::views::ImportResult;
use crate::mcp::views::ModelList;
use crate::mcp::views::NoteCards;
use crate::mcp::views::NoteView;
use crate::mcp::views::ReviewResult;
use crate::mcp::views::RolloverView;
use crate::mcp::views::StatsResult;

#[tool_router(vis = "pub(super)")]
impl RankiMcp {
    #[tool(
        title = "List decks",
        description = "List decks in the active collection",
        annotations(
            title = "List decks",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    pub(super) fn list_decks(
        &self,
        Parameters(_): Parameters<ListDecksInput>,
    ) -> Result<Json<DeckList>, ToolError> {
        decks::list_decks(self)
    }

    #[tool(
        title = "List models",
        description = "List installed note types and available stock note types",
        annotations(
            title = "List models",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    pub(super) fn list_models(
        &self,
        Parameters(_): Parameters<ListDecksInput>,
    ) -> Result<Json<ModelList>, ToolError> {
        models::list_models(self)
    }

    #[tool(
        title = "Create deck",
        description = "Create a deck in the active collection",
        annotations(
            title = "Create deck",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub(super) fn create_deck(
        &self,
        Parameters(input): Parameters<CreateDeckInput>,
    ) -> Result<Json<DeckView>, ToolError> {
        decks::create_deck(self, &input)
    }

    #[tool(
        title = "Rename deck",
        description = "Rename a deck and its subdecks",
        annotations(
            title = "Rename deck",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub(super) fn rename_deck(
        &self,
        Parameters(input): Parameters<RenameDeckInput>,
    ) -> Result<Json<DeckView>, ToolError> {
        decks::rename_deck(self, &input)
    }

    #[tool(
        title = "Remove deck",
        description = "Remove a deck, its subdecks, and their cards",
        annotations(
            title = "Remove deck",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub(super) fn remove_deck(
        &self,
        Parameters(input): Parameters<RemoveDeckInput>,
    ) -> Result<Json<DeckView>, ToolError> {
        decks::remove_deck(self, &input)
    }

    #[tool(
        title = "Get deck config",
        description = "Read a deck's daily new and review limits",
        annotations(
            title = "Get deck config",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    pub(super) fn get_deck_config(
        &self,
        Parameters(input): Parameters<GetDeckConfigInput>,
    ) -> Result<Json<DeckConfigView>, ToolError> {
        decks::get_deck_config(self, &input)
    }

    #[tool(
        title = "Set deck config",
        description = "Set a deck's daily new and review limits",
        annotations(
            title = "Set deck config",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    pub(super) fn set_deck_config(
        &self,
        Parameters(input): Parameters<SetDeckConfigInput>,
    ) -> Result<Json<DeckConfigView>, ToolError> {
        decks::set_deck_config(self, &input)
    }

    #[tool(
        title = "Get rollover",
        description = "Read the hour a new Anki day starts",
        annotations(
            title = "Get rollover",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    pub(super) fn get_rollover(
        &self,
        Parameters(_): Parameters<GetRolloverInput>,
    ) -> Result<Json<RolloverView>, ToolError> {
        collection::get_rollover(self)
    }

    #[tool(
        title = "Set rollover",
        description = "Set the hour a new Anki day starts, 0 to 23",
        annotations(
            title = "Set rollover",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    pub(super) fn set_rollover(
        &self,
        Parameters(input): Parameters<SetRolloverInput>,
    ) -> Result<Json<RolloverView>, ToolError> {
        collection::set_rollover(self, &input)
    }

    #[tool(
        title = "Due cards",
        description = "List due cards with their note text",
        annotations(
            title = "Due cards",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    pub(super) fn due_cards(
        &self,
        Parameters(input): Parameters<DueCardsInput>,
    ) -> Result<Json<DueCards>, ToolError> {
        cards::due_cards(self, &input)
    }

    #[tool(
        title = "Find cards",
        description = "Find card ids with an Anki search query",
        annotations(
            title = "Find cards",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    pub(super) fn find_cards(
        &self,
        Parameters(input): Parameters<FindCardsInput>,
    ) -> Result<Json<CardIds>, ToolError> {
        search::find_cards(self, &input)
    }

    #[tool(
        title = "Get card",
        description = "Read one card and its note",
        annotations(
            title = "Get card",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    pub(super) fn get_card(
        &self,
        Parameters(input): Parameters<GetCardInput>,
    ) -> Result<Json<CardAndNote>, ToolError> {
        cards::get_card(self, &input)
    }

    #[tool(
        title = "Get cards",
        description = "Read up to 200 cards and their notes by id",
        annotations(
            title = "Get cards",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    pub(super) fn get_cards(
        &self,
        Parameters(input): Parameters<GetCardsInput>,
    ) -> Result<Json<CardList>, ToolError> {
        cards::get_cards(self, &input)
    }

    #[tool(
        title = "Get note",
        description = "Read one note by id",
        annotations(
            title = "Get note",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    pub(super) fn get_note(
        &self,
        Parameters(input): Parameters<GetNoteInput>,
    ) -> Result<Json<NoteView>, ToolError> {
        notes::get_note(self, &input)
    }

    #[tool(
        title = "Add note",
        description = "Add a note and its generated cards",
        annotations(
            title = "Add note",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub(super) fn add_note(
        &self,
        Parameters(input): Parameters<AddNoteInput>,
    ) -> Result<Json<NoteCards>, ToolError> {
        notes::add_note(self, input)
    }

    #[tool(
        title = "Update note",
        description = "Update a note's fields, tags, note type, or deck",
        annotations(
            title = "Update note",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub(super) fn update_note(
        &self,
        Parameters(input): Parameters<UpdateNoteInput>,
    ) -> Result<Json<NoteView>, ToolError> {
        notes::update_note(self, input)
    }

    #[tool(
        title = "Answer card",
        description = "Answer a card and record a review",
        annotations(
            title = "Answer card",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub(super) fn answer_card(
        &self,
        Parameters(input): Parameters<AnswerCardInput>,
    ) -> Result<Json<ReviewResult>, ToolError> {
        review::answer_card(self, input)
    }

    #[tool(
        title = "Deck stats",
        description = "Return card counts for a deck",
        annotations(
            title = "Deck stats",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    pub(super) fn stats(
        &self,
        Parameters(input): Parameters<StatsInput>,
    ) -> Result<Json<StatsResult>, ToolError> {
        stats::stats(self, &input)
    }

    #[tool(
        title = "Import package",
        description = "Import an Anki package from the collection directory",
        annotations(
            title = "Import package",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub(super) fn import_apkg(
        &self,
        Parameters(input): Parameters<PackageInput>,
    ) -> Result<Json<ImportResult>, ToolError> {
        package::import_apkg(self, input)
    }

    #[tool(
        title = "Export package",
        description = "Export the collection to a new Anki package",
        annotations(
            title = "Export package",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    pub(super) fn export_apkg(
        &self,
        Parameters(input): Parameters<PackageInput>,
    ) -> Result<Json<ExportResult>, ToolError> {
        package::export_apkg(self, input)
    }
}
