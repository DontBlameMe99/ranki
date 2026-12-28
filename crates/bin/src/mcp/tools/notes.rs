use ranki_core::Store;
use ranki_model::DuplicateScope;
use ranki_storage::NoteUpdate;
use rmcp::Json;

use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::error::invalid;
use crate::mcp::error::math_tool_error;
use crate::mcp::inputs::AddNoteInput;
use crate::mcp::inputs::DuplicateScopeInput;
use crate::mcp::inputs::GetNoteInput;
use crate::mcp::inputs::UpdateNoteInput;
use crate::mcp::inputs::require_confirm;
use crate::mcp::inputs::resolve_deck_id;
use crate::mcp::inputs::resolve_model_id;
use crate::mcp::inputs::validate_fields;
use crate::mcp::views::NoteCards;
use crate::mcp::views::NoteView;
use crate::mcp::views::note_view;
use crate::store::check_expected_modified;

impl RankiMcp {
    pub(super) fn get_note_data(
        &self,
        input: &GetNoteInput,
    ) -> Result<Json<NoteView>, ToolError> {
        let note = self.store()?.note(input.id)?.ok_or_else(|| {
            ToolError::from(ranki_model::StoreError::NotFound(format!(
                "note {}",
                input.id
            )))
        })?;
        Ok(Json(note_view(&note)))
    }

    pub(super) fn add_note_data(
        &self,
        input: AddNoteInput,
    ) -> Result<Json<NoteCards>, ToolError> {
        require_confirm(input.confirm)?;
        validate_fields(&input.fields)?;
        let mut store = self.store()?;
        let fields =
            ranki_math::to_storage(self.math_syntax, &input.fields, &[])
                .map_err(|errors| math_tool_error(&errors))?;
        let deck_id =
            resolve_deck_id(&store, input.deck_id, input.deck_name.as_deref())?
                .ok_or_else(|| invalid("deck_id or deck_name is required"))?;
        let model_id = resolve_model_id(
            &mut store,
            input.model_id,
            input.model_name.as_deref(),
        )?;
        let note = ranki_model::NewNote {
            model_id,
            deck_id,
            fields,
            tags: input.tags,
        };
        let duplicate_scope = match input
            .duplicate_scope
            .unwrap_or(DuplicateScopeInput::Collection)
        {
            DuplicateScopeInput::Collection => DuplicateScope::new_collection(),
            DuplicateScopeInput::Deck => DuplicateScope::deck(Some(deck_id))
                .checking_children(input.check_children.unwrap_or(false))
                .checking_all_models(input.check_all_models.unwrap_or(false)),
        };
        let options = ranki_model::AddNoteOptions {
            allow_duplicate: input.allow_duplicate.unwrap_or(false),
            duplicate_scope,
        };
        let card_ids = store.add_note_with_options(&note, &options)?;
        Ok(Json(NoteCards { card_ids }))
    }

    pub(super) fn update_note_data(
        &self,
        input: UpdateNoteInput,
    ) -> Result<Json<NoteView>, ToolError> {
        require_confirm(input.confirm)?;
        if let Some(fields) = &input.fields {
            validate_fields(fields)?;
        }
        let mut store = self.store()?;
        let mut note = store.note(input.id)?.ok_or_else(|| {
            ToolError::from(ranki_model::StoreError::NotFound(format!(
                "note {}",
                input.id
            )))
        })?;
        check_expected_modified(note.modified, input.expected_modified)
            .map_err(ToolError::call)?;
        if let Some(editor_text) = input.fields {
            let loaded = ranki_math::to_editor(self.math_syntax, &note.fields);
            let missing = loaded
                .iter()
                .skip(editor_text.len())
                .map(|known| known.editor.clone())
                .collect::<Vec<_>>();
            let mut authored = editor_text;
            authored.extend(missing);
            note.fields =
                ranki_math::to_storage(self.math_syntax, &authored, &loaded)
                    .map_err(|errors| math_tool_error(&errors))?;
        }
        if let Some(tags) = input.tags {
            note.tags = tags;
        }
        if input.model_id.is_some() || input.model_name.is_some() {
            note.model_id = resolve_model_id(
                &mut store,
                input.model_id,
                input.model_name.as_deref(),
            )?;
        }
        let deck_id =
            resolve_deck_id(&store, input.deck_id, input.deck_name.as_deref())?;
        store.update_note_checked(NoteUpdate::new(
            &note,
            deck_id,
            input.expected_modified,
        ))?;
        let updated = store.note(input.id)?.ok_or_else(|| {
            ToolError::from(ranki_model::StoreError::NotFound(format!(
                "note {}",
                input.id
            )))
        })?;
        Ok(Json(note_view(&updated)))
    }
}
