//! Serialized projections of decks, cards, notes, and reviews for tool results.

use ranki_model::Id;
use rmcp::schemars;
use rmcp::schemars::JsonSchema;
use serde::Serialize;

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct DeckView {
    pub(super) id: Id,
    pub(super) name: String,
    pub(super) description: String,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum CardTypeView {
    New,
    Learning,
    Review,
    Relearning,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum CardQueueView {
    New,
    Learning,
    Review,
    DayLearning,
    Suspended,
    Buried,
    Preview,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct CardView {
    pub(super) id: Id,
    pub(super) note_id: Id,
    pub(super) deck_id: Id,
    pub(super) ordinal: u16,
    pub(super) modified: i64,
    pub(super) usn: i32,
    pub(super) card_type: CardTypeView,
    pub(super) queue: CardQueueView,
    pub(super) due: i64,
    pub(super) interval: i32,
    pub(super) factor: u32,
    pub(super) reps: u32,
    pub(super) lapses: u32,
    pub(super) left: u32,
    pub(super) original_due: i64,
    pub(super) original_deck_id: Id,
    pub(super) flags: i32,
    pub(super) data: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct NoteView {
    pub(super) id: Id,
    pub(super) guid: String,
    pub(super) model_id: Id,
    pub(super) modified: i64,
    pub(super) usn: i32,
    pub(super) tags: Vec<String>,
    pub(super) fields: Vec<String>,
    pub(super) sort_field: String,
    pub(super) checksum: i32,
    pub(super) flags: i32,
    pub(super) data: String,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(super) enum RevLogKindView {
    Learn,
    Review,
    Relearn,
    Filtered,
    Manual,
    Rescheduled,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct RevLogView {
    pub(super) id: Id,
    pub(super) card_id: Id,
    pub(super) usn: i32,
    pub(super) ease: u8,
    pub(super) interval: i32,
    pub(super) last_interval: i32,
    pub(super) factor: u32,
    pub(super) time_ms: u32,
    pub(super) kind: RevLogKindView,
}

#[expect(
    clippy::struct_field_names,
    reason = "the MCP schema fixes these field names"
)]
#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct StatsView {
    pub(super) new_cards: usize,
    pub(super) learning_cards: usize,
    pub(super) review_cards: usize,
    pub(super) total_cards: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct DeckList {
    pub(super) decks: Vec<DeckView>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct DeckConfigView {
    pub(super) id: Id,
    pub(super) name: String,
    pub(super) new_per_day: u32,
    pub(super) reviews_per_day: u32,
}

impl DeckConfigView {
    pub(super) const fn from_settings(
        id: Id,
        name: String,
        settings: &ranki_model::DeckSettings,
    ) -> Self {
        Self {
            id,
            name,
            new_per_day: settings.new_per_day,
            reviews_per_day: settings.reviews_per_day,
        }
    }
}

impl From<ranki_model::DeckStats> for StatsView {
    fn from(stats: ranki_model::DeckStats) -> Self {
        Self {
            new_cards: stats.new_cards,
            learning_cards: stats.learning_cards,
            review_cards: stats.review_cards,
            total_cards: stats.total_cards,
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct RolloverView {
    pub(super) hour: u8,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct ModelView {
    pub(super) id: Option<Id>,
    pub(super) name: String,
    pub(super) fields: Vec<String>,
    pub(super) templates: Vec<String>,
}

pub(super) fn model_view(model: &ranki_model::NoteModel) -> ModelView {
    ModelView {
        id: (model.id != 0).then_some(model.id),
        name: model.name.clone(),
        fields: model.fields.clone(),
        templates: model
            .templates
            .iter()
            .map(|template| template.name.clone())
            .collect(),
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct ModelList {
    pub(super) models: Vec<ModelView>,
    pub(super) stock_models: Vec<ModelView>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct DueCardView {
    #[serde(flatten)]
    pub(super) card: CardView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) note: Option<NoteView>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct DueCards {
    pub(super) cards: Vec<DueCardView>,
    pub(super) now_secs: i64,
    pub(super) next_offset: Option<usize>,
    pub(super) has_more: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
#[expect(
    clippy::struct_field_names,
    reason = "the MCP schema fixes this field name"
)]
pub(super) struct CardIds {
    pub(super) card_ids: Vec<Id>,
    pub(super) next_offset: Option<usize>,
    pub(super) has_more: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct CardAndNote {
    pub(super) card: Option<CardView>,
    pub(super) note: Option<NoteView>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct CardList {
    pub(super) cards: Vec<CardAndNote>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct NoteCards {
    pub(super) card_ids: Vec<Id>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct ReviewResult {
    pub(super) card: CardView,
    pub(super) revlog: RevLogView,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct StatsResult {
    pub(super) stats: StatsView,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct ImportResult {
    pub(super) path: String,
    pub(super) notes_added: usize,
    pub(super) cards_added: usize,
    pub(super) media_count: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct ExportResult {
    pub(super) path: String,
    pub(super) bytes: u64,
}

pub(super) fn deck_view(deck: &ranki_model::Deck) -> DeckView {
    DeckView {
        id: deck.id,
        name: deck.name.clone(),
        description: deck.description.clone(),
    }
}

pub(super) fn card_view(card: &ranki_model::Card) -> CardView {
    let card_type = match card.card_type {
        ranki_model::CardType::New => CardTypeView::New,
        ranki_model::CardType::Learning => CardTypeView::Learning,
        ranki_model::CardType::Review => CardTypeView::Review,
        ranki_model::CardType::Relearning => CardTypeView::Relearning,
    };
    let queue_view = match card.queue {
        ranki_model::CardQueue::New => CardQueueView::New,
        ranki_model::CardQueue::Learning => CardQueueView::Learning,
        ranki_model::CardQueue::Review => CardQueueView::Review,
        ranki_model::CardQueue::DayLearning => CardQueueView::DayLearning,
        ranki_model::CardQueue::Suspended => CardQueueView::Suspended,
        ranki_model::CardQueue::Buried
        | ranki_model::CardQueue::ManuallyBuried => CardQueueView::Buried,
        ranki_model::CardQueue::Preview => CardQueueView::Preview,
    };
    CardView {
        id: card.id,
        note_id: card.note_id,
        deck_id: card.deck_id,
        ordinal: card.ordinal,
        modified: card.modified,
        usn: card.usn,
        card_type,
        queue: queue_view,
        due: card.due,
        interval: card.interval,
        factor: card.factor,
        reps: card.reps,
        lapses: card.lapses,
        left: card.left,
        original_due: card.original_due,
        original_deck_id: card.original_deck_id,
        flags: card.flags,
        data: card.data.clone(),
    }
}

pub(super) fn note_view(note: &ranki_model::Note) -> NoteView {
    NoteView {
        id: note.id,
        guid: note.guid.clone(),
        model_id: note.model_id,
        modified: note.modified,
        usn: note.usn,
        tags: note.tags.clone(),
        fields: note.fields.clone(),
        sort_field: note.sort_field.clone(),
        checksum: note.checksum,
        flags: note.flags,
        data: note.data.clone(),
    }
}

const fn kind_view(kind: ranki_model::RevLogKind) -> RevLogKindView {
    match kind {
        ranki_model::RevLogKind::Learn => RevLogKindView::Learn,
        ranki_model::RevLogKind::Review => RevLogKindView::Review,
        ranki_model::RevLogKind::Relearn => RevLogKindView::Relearn,
        ranki_model::RevLogKind::Filtered => RevLogKindView::Filtered,
        ranki_model::RevLogKind::Manual => RevLogKindView::Manual,
        ranki_model::RevLogKind::Rescheduled => RevLogKindView::Rescheduled,
    }
}

pub(super) const fn revlog_view(log: &ranki_model::RevLog) -> RevLogView {
    RevLogView {
        id: log.id,
        card_id: log.card_id,
        usn: log.usn,
        ease: log.ease,
        interval: log.interval,
        last_interval: log.last_interval,
        factor: log.factor,
        time_ms: log.time_ms,
        kind: kind_view(log.kind),
    }
}
