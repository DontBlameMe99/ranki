use clap::Subcommand;
use ranki_model::FilteredDeck;
use ranki_model::FilteredOrder;
use ranki_model::FilteredSearchTerm;
use ranki_model::Store;
use serde_json::json;

use crate::CliError;
use crate::CliResult;
use crate::cli::DeckRef;
use crate::commands::StoreContext;
use crate::output::OutputFormat;
use crate::output::write_json;
use crate::output::write_line;
use crate::store::deck_by_id;
use crate::store::now_secs;

pub fn list_decks(ctx: &StoreContext<'_>) -> CliResult<()> {
    let decks = ctx.collection.decks()?;
    if matches!(ctx.output, OutputFormat::Json) {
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

#[derive(Debug, clap::Args)]
pub struct CreateDeckArgs {
    /// Deck name; use `::` for subdecks.
    pub name: String,
}

impl CreateDeckArgs {
    pub fn run(self, ctx: &mut StoreContext<'_>) -> CliResult<()> {
        let deck = ctx.collection.create_deck(&self.name)?;
        write_line(format_args!("created\t{}\t{}", deck.id, deck.name))
    }
}

#[derive(Debug, clap::Args)]
pub struct RenameDeckArgs {
    #[arg(value_name = "ID_OR_NAME")]
    pub deck: DeckRef,
    pub name: String,
}

impl RenameDeckArgs {
    pub fn run(self, ctx: &mut StoreContext<'_>) -> CliResult<()> {
        let deck_id = ctx.resolve_deck(&self.deck)?;
        let renamed = ctx.collection.rename_deck(deck_id, &self.name)?;
        write_line(format_args!("renamed\t{}\t{}", renamed.id, renamed.name))
    }
}

#[derive(Debug, clap::Args)]
pub struct RemoveDeckArgs {
    #[arg(value_name = "ID_OR_NAME")]
    pub deck: DeckRef,
    /// Remove decks that contain cards.
    #[arg(long)]
    pub force: bool,
}

impl RemoveDeckArgs {
    pub fn run(self, ctx: &mut StoreContext<'_>) -> CliResult<()> {
        let deck_id = ctx.resolve_deck(&self.deck)?;
        let deck = deck_by_id(ctx.collection, deck_id)?;
        require_force(ctx, &deck, self.force)?;
        ctx.collection.remove_deck(deck_id)?;
        write_line(format_args!("removed\t{}\t{}", deck.id, deck.name))
    }
}

fn require_force(
    ctx: &StoreContext<'_>,
    deck: &ranki_model::Deck,
    force: bool,
) -> CliResult<()> {
    if force {
        return Ok(());
    }
    let cards = ctx
        .collection
        .stats(Some(deck.id), now_secs()?)?
        .total_cards;
    if cards == 0 {
        return Ok(());
    }
    Err(CliError::Message(format!(
        "deck {} ({}) has {cards} cards; pass --force to remove it",
        deck.id, deck.name
    )))
}

#[derive(Debug, Subcommand)]
pub enum FilteredCommand {
    /// Create a filtered deck and fill it from its search.
    Create(FilterCreateArgs),
    /// Refill a filtered deck from its saved searches.
    Rebuild {
        #[arg(value_name = "ID_OR_NAME")]
        deck: DeckRef,
    },
    /// Put every card back in its home deck.
    Empty {
        #[arg(value_name = "ID_OR_NAME")]
        deck: DeckRef,
    },
    /// Show a filtered deck's definition.
    Show {
        #[arg(value_name = "ID_OR_NAME")]
        deck: DeckRef,
    },
}

impl FilteredCommand {
    pub fn run(self, ctx: &mut StoreContext<'_>) -> CliResult<()> {
        match self {
            Self::Create(args) => args.run(ctx),
            Self::Rebuild { deck } => rebuild_filtered(ctx, &deck),
            Self::Empty { deck } => empty_filtered(ctx, &deck),
            Self::Show { deck } => show_filtered(ctx, &deck),
        }
    }
}

#[derive(Debug, clap::Args)]
pub struct FilterCreateArgs {
    /// Deck name; use `::` for subdecks.
    #[arg(long)]
    pub name: String,
    /// Anki search that selects the cards. Empty means every card.
    #[arg(long, default_value = "", allow_hyphen_values = true)]
    pub search: String,
    /// How many matching cards to gather.
    #[arg(long, default_value = "100", value_parser = crate::cli::parse_gather_limit)]
    pub limit: usize,
    /// The order cards are gathered and reviewed in.
    #[arg(long, default_value = "due", value_parser = crate::cli::parse_order)]
    pub order: FilteredOrder,
    /// A second search, gathered after the first one.
    #[arg(long, allow_hyphen_values = true)]
    pub second_search: Option<String>,
    /// How many cards the second search gathers.
    #[arg(long, default_value = "100", value_parser = crate::cli::parse_gather_limit)]
    pub second_limit: usize,
    /// Order for the second search; defaults to the first order.
    #[arg(long, value_parser = crate::cli::parse_order)]
    pub second_order: Option<FilteredOrder>,
    #[command(flatten)]
    pub preview: FilterPreviewArgs,
    /// Keep the deck even when the search matches no cards.
    #[arg(long)]
    pub allow_empty: bool,
}

#[derive(Debug, clap::Args)]
pub struct FilterPreviewArgs {
    /// Show cards without changing their real scheduling.
    #[arg(long)]
    pub no_reschedule: bool,
    /// Delay before a failed card returns in preview mode, in seconds.
    #[arg(long, default_value = "60")]
    pub preview_again: u32,
    /// Delay before a hard card returns in preview mode, in seconds.
    #[arg(long, default_value = "600")]
    pub preview_hard: u32,
    /// Delay before a good card returns in preview mode, in seconds.
    #[arg(long, default_value = "0")]
    pub preview_good: u32,
}

impl FilterCreateArgs {
    fn definition(&self) -> FilteredDeck {
        let mut terms = vec![FilteredSearchTerm {
            search: self.search.clone(),
            limit: gather_limit(self.limit),
            order: self.order,
        }];
        if let Some(second) = &self.second_search {
            terms.push(FilteredSearchTerm {
                search: second.clone(),
                limit: gather_limit(self.second_limit),
                order: self.second_order.unwrap_or(self.order),
            });
        }
        FilteredDeck {
            reschedule: !self.preview.no_reschedule,
            terms,
            preview_again_secs: self.preview.preview_again,
            preview_hard_secs: self.preview.preview_hard,
            preview_good_secs: self.preview.preview_good,
            unknown_fields: Vec::new(),
        }
    }

    pub fn run(self, ctx: &mut StoreContext<'_>) -> CliResult<()> {
        let definition = self.definition();
        let (id, cards) = if self.allow_empty {
            ctx.collection
                .create_filtered_deck_allowing_empty(&self.name, &definition)?
        } else {
            ctx.collection
                .create_filtered_deck(&self.name, &definition)?
        };
        if matches!(ctx.output, OutputFormat::Json) {
            return write_json(&json!({
                "id": id,
                "name": self.name,
                "cards": cards,
                "reschedule": definition.reschedule,
            }));
        }
        write_line(format_args!("created\t{id}\t{}\t{cards}", self.name))
    }
}

fn rebuild_filtered(
    ctx: &mut StoreContext<'_>,
    deck: &DeckRef,
) -> CliResult<()> {
    let deck_id = ctx.resolve_deck(deck)?;
    let cards = ctx.collection.rebuild_filtered_deck(deck_id)?;
    if matches!(ctx.output, OutputFormat::Json) {
        return write_json(&json!({"id": deck_id, "cards": cards}));
    }
    write_line(format_args!("rebuilt\t{deck_id}\t{cards}"))
}

fn empty_filtered(ctx: &mut StoreContext<'_>, deck: &DeckRef) -> CliResult<()> {
    let deck_id = ctx.resolve_deck(deck)?;
    let cards = ctx.collection.empty_filtered_deck(deck_id)?;
    if matches!(ctx.output, OutputFormat::Json) {
        return write_json(&json!({"id": deck_id, "returned": cards}));
    }
    write_line(format_args!("emptied\t{deck_id}\t{cards}"))
}

fn show_filtered(ctx: &StoreContext<'_>, deck: &DeckRef) -> CliResult<()> {
    let deck_id = ctx.resolve_deck(deck)?;
    let Some(definition) = ctx.collection.filtered_deck(deck_id)? else {
        return Err(CliError::Message(format!(
            "deck {deck_id} is not a filtered deck"
        )));
    };
    if matches!(ctx.output, OutputFormat::Json) {
        return write_json(&json!({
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
        }));
    }
    write_line(format_args!("reschedule\t{}", definition.reschedule))?;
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
    ))
}

fn gather_limit(limit: usize) -> u32 {
    u32::try_from(limit).unwrap_or(u32::MAX)
}
