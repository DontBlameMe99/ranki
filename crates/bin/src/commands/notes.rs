use ranki_model::Id;
use ranki_model::NewNote;
use ranki_model::Store;
use ranki_storage::NoteUpdate;
use serde_json::json;

use crate::CliError;
use crate::CliResult;
use crate::cli::DeckRef;
use crate::cli::ModelRef;
use crate::commands::StoreContext;
use crate::output::write_line;
use crate::store::check_expected_modified;
use crate::store::model_by_id;
use crate::store::resolve_deck_ref;
use crate::store::resolve_model_ref;
use crate::store::validate_note_fields;

#[derive(Debug, clap::Args)]
pub struct AddNoteArgs {
    /// Note model id or name.
    #[arg(
        long = "model",
        visible_alias = "model-id",
        value_name = "ID_OR_NAME"
    )]
    pub model: ModelRef,
    /// Deck id or name for the new cards.
    #[arg(long = "deck", visible_alias = "deck-id", value_name = "ID_OR_NAME")]
    pub deck: DeckRef,
    /// Note fields in the model's field order; repeat once per field.
    #[arg(long = "field", value_name = "TEXT", allow_hyphen_values = true)]
    pub fields: Vec<String>,
    /// Tag to add; repeat once per tag.
    #[arg(long = "tag", value_name = "TAG", allow_hyphen_values = true)]
    pub tags: Vec<String>,
}

impl AddNoteArgs {
    fn build_note(self, ctx: &mut StoreContext<'_>) -> CliResult<NewNote> {
        let model_id = resolve_model_ref(ctx.collection, &self.model, true)?;
        let deck_id = resolve_deck_ref(ctx.collection, &self.deck)?;
        let model = model_by_id(ctx.collection, model_id)?;
        validate_note_fields(&model, &self.fields, false)
            .map_err(CliError::Message)?;
        Ok(NewNote {
            model_id,
            deck_id,
            fields: self.fields,
            tags: self.tags,
        })
    }

    pub fn run(self, ctx: &mut StoreContext<'_>) -> CliResult<()> {
        let mut note = self.build_note(ctx)?;
        note.fields = ctx.convert_math_fields(&note.fields, &[])?;
        for id in ctx.collection.add_note(&note)? {
            write_line(format_args!("{id}"))?;
        }
        Ok(())
    }
}

#[derive(Debug, clap::Args)]
#[command(group(
    clap::ArgGroup::new("note_edit")
        .required(true)
        .multiple(true)
        .args(["fields", "tags", "clear_tags", "deck"])
))]
pub struct NoteEditArgs {
    /// Note id to edit.
    pub note_id: Id,
    /// Note fields in the model's field order; repeat once per field.
    #[arg(long = "field", value_name = "TEXT", allow_hyphen_values = true)]
    pub fields: Vec<String>,
    /// Replace all tags; repeat once per tag.
    #[arg(
        long = "tag",
        value_name = "TAG",
        conflicts_with = "clear_tags",
        allow_hyphen_values = true
    )]
    pub tags: Vec<String>,
    /// Remove all tags.
    #[arg(long)]
    pub clear_tags: bool,
    /// Move the note's cards to this deck.
    #[arg(long, visible_alias = "deck-id", value_name = "ID_OR_NAME")]
    pub deck: Option<DeckRef>,
    /// Reject the edit if the note changed since this modification time.
    #[arg(long, value_name = "SECONDS")]
    pub expected_modified: Option<i64>,
}

impl NoteEditArgs {
    fn validate(
        &self,
        ctx: &StoreContext<'_>,
        note: &ranki_model::Note,
    ) -> CliResult<()> {
        check_expected_modified(note.modified, self.expected_modified)
            .map_err(CliError::Message)?;
        let model = model_by_id(ctx.collection, note.model_id)?;
        validate_note_fields(&model, &self.fields, true)
            .map_err(CliError::Message)
    }

    pub fn run(self, ctx: &mut StoreContext<'_>) -> CliResult<()> {
        let mut note = ctx.collection.note(self.note_id)?.ok_or_else(|| {
            CliError::Message(format!("note not found: {}", self.note_id))
        })?;
        self.validate(ctx, &note)?;
        if !self.fields.is_empty() {
            let loaded = ranki_math::to_editor(ctx.math_syntax, &note.fields);
            note.fields = ctx.convert_math_fields(&self.fields, &loaded)?;
        }
        if self.clear_tags {
            note.tags.clear();
        } else if !self.tags.is_empty() {
            note.tags = self.tags;
        }
        let deck_id = self
            .deck
            .as_ref()
            .map(|selected| ctx.resolve_deck(selected))
            .transpose()?;
        ctx.collection.update_note_checked(NoteUpdate::new(
            &note,
            deck_id,
            self.expected_modified,
        ))?;
        let modified = ctx
            .collection
            .note(self.note_id)?
            .map(|saved| saved.modified)
            .ok_or_else(|| {
                CliError::Message(format!("note not found: {}", self.note_id))
            })?;
        write_line(format_args!("edited\t{}\t{modified}", self.note_id))
    }
}

pub fn delete_note(ctx: &mut StoreContext<'_>, note_id: Id) -> CliResult<()> {
    let Some(note) = ctx.collection.note(note_id)? else {
        return Err(CliError::Message(format!("note not found: {note_id}")));
    };
    if ctx.collection.card_ids_for_note(note_id)?.is_empty() {
        return Err(CliError::Message(format!("note has no cards: {note_id}")));
    }
    ctx.collection.remove_note(note_id)?;
    ctx.prune_media(&note.fields);
    ctx.emit_status(
        &json!({"action": "note-delete", "note_id": note_id}),
        &format!("deleted-note\t{note_id}"),
    )
}
