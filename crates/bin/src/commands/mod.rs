pub mod cards;
pub mod check;
pub mod decks;
#[cfg(feature = "desktop")]
pub mod gui;
pub mod limits;
pub mod models;
pub mod notes;
pub mod occlusion;
pub mod package;
pub mod review;
pub mod search;
pub mod shared;
pub mod stats;

use std::path::Path;

use ranki_core::FsrsScheduler;
use ranki_math::FieldError;
use ranki_model::Id;
use ranki_model::MathSyntax;
use ranki_storage::Collection;
use serde_json::Value;

use crate::CliError;
use crate::CliResult;
use crate::cli::DeckRef;
use crate::commands::shared::prune_media;
use crate::output::OutputFormat;
use crate::output::write_json;
use crate::store::math_error_value;
use crate::store::resolve_deck_ref;

pub struct StoreContext<'a> {
    pub collection: &'a mut Collection,
    pub media_dir: &'a Path,
    pub scheduler: &'a FsrsScheduler,
    pub math_syntax: MathSyntax,
    pub output: OutputFormat,
}

impl StoreContext<'_> {
    pub fn resolve_deck(&self, deck: &DeckRef) -> CliResult<Id> {
        resolve_deck_ref(self.collection, deck)
    }

    pub fn emit_status(&self, value: &Value, text: &str) -> CliResult<()> {
        self.output.emit_status(value, text)
    }

    pub fn prune_media(&self, fields: &[String]) {
        prune_media(self.collection, self.media_dir, fields);
    }

    pub fn convert_math_fields(
        &self,
        fields: &[String],
        loaded: &[ranki_math::LoadedField],
    ) -> CliResult<Vec<String>> {
        ranki_math::to_storage(self.math_syntax, fields, loaded)
            .map_err(|errors| self.math_error(&errors))
    }

    fn math_error(&self, errors: &[FieldError]) -> CliError {
        if self.output == OutputFormat::Json {
            let _ = write_json(&math_error_value(errors));
        }
        let messages = errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        CliError::Message(format!("invalid math: {messages}"))
    }
}
