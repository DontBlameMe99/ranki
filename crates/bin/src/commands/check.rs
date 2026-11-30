//! The collection self-check subcommand.

use ranki_model::Store;
use serde_json::json;
use std::path::Path;

use crate::CliResult;
use crate::output::write_json;
use crate::output::write_line;
use crate::store::now_secs;
use crate::store::open_or_create;

pub fn check(path: &Path, json: bool) -> CliResult<()> {
    let collection = open_or_create(path)?;
    collection.decks()?;
    collection.models()?;
    collection.stats(None, now_secs()?)?;
    collection.collection_modified()?;
    collection.checkpoint()?;
    collection.close()?;
    if json {
        return write_json(&json!({"ok": true}));
    }
    write_line(format_args!("ok"))
}
