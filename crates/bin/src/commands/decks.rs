//! Deck listing, creation, renaming, and removal.

use ranki_model::FilteredDeck;
use ranki_model::FilteredSearchTerm;
use ranki_model::Id;
use ranki_model::Store;
use ranki_storage::Collection;
use serde_json::json;

use crate::CliError;
use crate::CliResult;
use crate::cli::Command;
use crate::cli::DeckRef;
use crate::cli::FilteredCommand;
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
        Command::SyncAfterQuit
        | Command::Decks
        | Command::DeckFilter { .. }
        | Command::Due { .. }
        | Command::Search { .. }
        | Command::Show { .. }
        | Command::CardSuspend { .. }
        | Command::CardUnsuspend { .. }
        | Command::CardMove { .. }
        | Command::CardForget { .. }
        | Command::CardReschedule { .. }
        | Command::CardSetDueDate { .. }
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
        | Command::ExportCsv { .. }
        | Command::DeckLimits { .. }
        | Command::Rollover { .. }
        | Command::Check { .. }
        | Command::MediaPurge { .. }
        | Command::Connect { .. }
        | Command::Sync { .. }
        | Command::Shared { .. }
        | Command::Mcp
        | Command::Completions { .. } => {}
    }
    Ok(())
}

/// Handles the filtered deck subcommands.
#[expect(
    clippy::too_many_lines,
    reason = "the four filtered subcommands share one match"
)]
#[expect(
    clippy::excessive_nesting,
    reason = "the create arm builds its terms and reports them"
)]
pub fn run_filter_command(
    collection: &mut Collection,
    command: Command,
    json_output: bool,
) -> CliResult<()> {
    let Command::DeckFilter { command } = command else {
        return Ok(());
    };
    match command {
        FilteredCommand::Create {
            name,
            search,
            limit,
            order,
            second_search,
            second_limit,
            second_order,
            no_reschedule,
            preview_again,
            preview_hard,
            preview_good,
            allow_empty,
        } => {
            let mut terms = vec![FilteredSearchTerm {
                search,
                limit: gather_limit(limit),
                order,
            }];
            if let Some(second) = second_search {
                terms.push(FilteredSearchTerm {
                    search: second,
                    limit: gather_limit(second_limit),
                    order: second_order.unwrap_or(order),
                });
            }
            let definition = FilteredDeck {
                reschedule: !no_reschedule,
                terms,
                preview_again_secs: preview_again,
                preview_hard_secs: preview_hard,
                preview_good_secs: preview_good,
                unknown_fields: Vec::new(),
            };
            let (id, cards) = collection.create_filtered_deck(
                &name,
                &definition,
                allow_empty,
            )?;
            if json_output {
                write_json(&json!({
                    "id": id,
                    "name": name,
                    "cards": cards,
                    "reschedule": definition.reschedule,
                }))?;
            } else {
                write_line(format_args!("created\t{id}\t{name}\t{cards}"))?;
            }
        }
        FilteredCommand::Rebuild { deck } => {
            let deck_id = resolve_deck(collection, &deck)?;
            let cards = collection.rebuild_filtered_deck(deck_id)?;
            if json_output {
                write_json(&json!({"id": deck_id, "cards": cards}))?;
            } else {
                write_line(format_args!("rebuilt\t{deck_id}\t{cards}"))?;
            }
        }
        FilteredCommand::Empty { deck } => {
            let deck_id = resolve_deck(collection, &deck)?;
            let cards = collection.empty_filtered_deck(deck_id)?;
            if json_output {
                write_json(&json!({"id": deck_id, "returned": cards}))?;
            } else {
                write_line(format_args!("emptied\t{deck_id}\t{cards}"))?;
            }
        }
        FilteredCommand::Show { deck } => {
            let deck_id = resolve_deck(collection, &deck)?;
            let Some(definition) = collection.filtered_deck(deck_id)? else {
                return Err(CliError::Message(format!(
                    "deck {deck_id} is not a filtered deck"
                )));
            };
            if json_output {
                write_json(&json!({
                    "id": deck_id,
                    "reschedule": definition.reschedule,
                    "terms": definition.terms.iter().map(|term| json!({
                        "search": term.search,
                        "limit": term.limit,
                        "order": term.order.slug(),
                    })).collect::<Vec<_>>(),
                    "preview_again_secs": definition.preview_again_secs,
                    "preview_hard_secs": definition.preview_hard_secs,
                    "preview_good_secs": definition.preview_good_secs,
                }))?;
            } else {
                write_line(format_args!(
                    "reschedule\t{}",
                    definition.reschedule
                ))?;
                for term in &definition.terms {
                    write_line(format_args!(
                        "term\t{}\t{}\t{}",
                        term.order.slug(),
                        term.limit,
                        term.search
                    ))?;
                }
                write_line(format_args!(
                    "preview\t{}\t{}\t{}",
                    definition.preview_again_secs,
                    definition.preview_hard_secs,
                    definition.preview_good_secs
                ))?;
            }
        }
    }
    Ok(())
}

fn gather_limit(limit: usize) -> u32 {
    u32::try_from(limit).unwrap_or(u32::MAX)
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
