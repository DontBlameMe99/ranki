//! Card search over Anki-style queries.

use ranki_model::Store;
use ranki_storage::Collection;
use serde_json::json;

use crate::CliResult;
use crate::output::card_json;
use crate::output::field_details;
use crate::output::print_fields;
use crate::output::write_json;
use crate::output::write_line;

#[expect(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "search output takes paging and output-format switches"
)]
pub fn print_search(
    collection: &Collection,
    query: &str,
    limit: Option<usize>,
    offset: Option<usize>,
    long: bool,
    json: bool,
) -> CliResult<()> {
    let ids = match (limit, offset) {
        (None, None) => collection.find_cards(query)?,
        _ => collection.find_cards_page(
            query,
            limit.unwrap_or(20),
            offset.unwrap_or(0),
        )?,
    };
    let details = if long {
        Some(field_details(collection, &ids)?)
    } else {
        None
    };
    if json {
        let rows = ids
            .iter()
            .map(|id| {
                card_json(
                    *id,
                    None,
                    details.as_ref().and_then(|all| all.get(id)),
                )
            })
            .collect::<Vec<_>>();
        return write_json(&json!({"cards": rows}));
    }
    for id in &ids {
        write_line(format_args!("{id}"))?;
        print_fields(details.as_ref().and_then(|all| all.get(id)))?;
    }
    Ok(())
}
