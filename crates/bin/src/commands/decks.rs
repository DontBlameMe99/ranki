//! Deck listing, creation, renaming, and removal.

use ranki_model::Id;
use ranki_model::Store;
use ranki_storage::Collection;
use serde_json::json;

use crate::CliError;
use crate::CliResult;
use crate::cli::Command;
use crate::cli::DeckRef;
use crate::output::write_json;
use crate::output::write_line;
use crate::store::now_secs;

pub fn list_decks(collection: &Collection, json: bool) -> CliResult<()> {
    let decks = collection.decks()?;
    if json {
        let rows = decks
            .iter()
            .map(|deck| json!({"id": deck.id, "name": deck.name}))
            .collect::<Vec<_>>();
        return write_json(&json!({"decks": rows}));
    }
    for deck in decks {
        write_line(format_args!("{}\t{}", deck.id, deck.name))?;
    }
    Ok(())
}

pub fn run_deck_command(
    collection: &mut Collection,
    command: Command,
) -> CliResult<()> {
    match command {
        Command::DeckCreate { name } => {
            let deck = collection.create_deck(&name)?;
            write_line(format_args!("created\t{}\t{}", deck.id, deck.name))?;
        }
        Command::DeckRename { deck, name } => {
            let deck_id = resolve_deck(collection, &deck)?;
            let renamed = collection.rename_deck(deck_id, &name)?;
            write_line(format_args!(
                "renamed\t{}\t{}",
                renamed.id, renamed.name
            ))?;
        }
        Command::DeckRemove { deck, force } => {
            let deck_id = resolve_deck(collection, &deck)?;
            let deck = deck_by_id(collection, deck_id)?;
            require_force(collection, &deck, force)?;
            collection.remove_deck(deck_id)?;
            write_line(format_args!("removed\t{}\t{}", deck.id, deck.name))?;
        }
        #[cfg(feature = "desktop")]
        Command::Gui { .. } => {}
        Command::Decks
        | Command::Due { .. }
        | Command::Search { .. }
        | Command::Show { .. }
        | Command::CardInfo { .. }
        | Command::CardSuspend { .. }
        | Command::CardUnsuspend { .. }
        | Command::CardMove { .. }
        | Command::CardDelete { .. }
        | Command::NoteDelete { .. }
        | Command::AddNote { .. }
        | Command::NoteEdit { .. }
        | Command::AddImageOcclusion { .. }
        | Command::Models
        | Command::Answer { .. }
        | Command::Stats { .. }
        | Command::Import { .. }
        | Command::Export { .. }
        | Command::ExportColpkg { .. }
        | Command::Check
        | Command::Connect { .. }
        | Command::Sync { .. }
        | Command::Mcp
        | Command::Completions { .. } => {}
    }
    Ok(())
}

fn require_force(
    collection: &Collection,
    deck: &ranki_model::Deck,
    force: bool,
) -> CliResult<()> {
    if force {
        return Ok(());
    }
    let cards = collection.stats(Some(deck.id), now_secs()?)?.total_cards;
    if cards == 0 {
        return Ok(());
    }
    Err(CliError::Message(format!(
        "deck {} ({}) has {cards} cards; pass --force to remove it",
        deck.id, deck.name
    )))
}

pub fn deck_by_id(
    collection: &Collection,
    id: Id,
) -> CliResult<ranki_model::Deck> {
    collection
        .deck_list()?
        .into_iter()
        .find(|deck| deck.id == id)
        .ok_or_else(|| CliError::Message(format!("deck not found: {id}")))
}

pub fn resolve_deck(collection: &Collection, deck: &DeckRef) -> CliResult<Id> {
    let id = match deck {
        DeckRef::Id(id, _) => *id,
        DeckRef::Name(name) => collection
            .deck_list()?
            .into_iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
            .map(|entry| entry.id)
            .ok_or_else(|| {
                CliError::Message(format!("deck not found: {deck}"))
            })?,
    };
    if !collection.deck_subtree(id)?.is_empty() {
        return Ok(id);
    }
    if let DeckRef::Id(_, original) = deck {
        let named = collection
            .deck_list()?
            .into_iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(original));
        if let Some(entry) = named {
            return Ok(entry.id);
        }
    }
    Err(match deck {
        DeckRef::Id(id, _) => CliError::Message(format!("deck {id} not found")),
        DeckRef::Name(_) => {
            CliError::Message(format!("deck not found: {deck}"))
        }
    })
}
