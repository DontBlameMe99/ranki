pub mod card_state;
pub mod cards;
pub mod decks;
pub mod media;
pub mod models;
pub mod notes;

use std::path::Path;

use ranki_core::FsrsScheduler;
use ranki_model::MathSyntax;
use ranki_storage::Collection;

pub struct ActionContext<'a> {
    pub store: &'a mut Collection,
    pub media_dir: &'a Path,
    pub scheduler: &'a FsrsScheduler,
    pub math_syntax: MathSyntax,
}
