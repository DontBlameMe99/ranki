//! Anki's filtered deck definition: saved searches, limits and preview delays.
//!
//! The values mirror `anki.decks.Deck.Filtered` one to one, including the
//! numeric order codes, so a definition survives a sync round trip.

use serde::{Deserialize, Serialize};

/// How Anki orders the cards it gathers into a filtered deck.
///
/// The numeric codes match the `Deck.Filtered.SearchTerm.Order` enum.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
pub enum FilteredOrder {
    #[default]
    OldestReviewedFirst,
    Random,
    IntervalsAscending,
    IntervalsDescending,
    Lapses,
    Added,
    Due,
    ReverseAdded,
    RetrievabilityAscending,
    RetrievabilityDescending,
    RelativeOverdueness,
}

impl FilteredOrder {
    /// The orders Ranki can reproduce exactly. Anki's three retrievability
    /// orders need the FSRS memory state in SQL, which Ranki does not have.
    pub const SUPPORTED: [Self; 8] = [
        Self::OldestReviewedFirst,
        Self::Random,
        Self::IntervalsAscending,
        Self::IntervalsDescending,
        Self::Lapses,
        Self::Added,
        Self::Due,
        Self::ReverseAdded,
    ];

    /// Every order Anki offers, in its UI order.
    pub const ALL: [Self; 11] = [
        Self::OldestReviewedFirst,
        Self::Random,
        Self::IntervalsAscending,
        Self::IntervalsDescending,
        Self::Lapses,
        Self::Added,
        Self::Due,
        Self::ReverseAdded,
        Self::RetrievabilityAscending,
        Self::RetrievabilityDescending,
        Self::RelativeOverdueness,
    ];

    #[must_use]
    pub const fn code(self) -> i32 {
        match self {
            Self::OldestReviewedFirst => 0,
            Self::Random => 1,
            Self::IntervalsAscending => 2,
            Self::IntervalsDescending => 3,
            Self::Lapses => 4,
            Self::Added => 5,
            Self::Due => 6,
            Self::ReverseAdded => 7,
            Self::RetrievabilityAscending => 8,
            Self::RetrievabilityDescending => 9,
            Self::RelativeOverdueness => 10,
        }
    }

    /// Unknown codes fall back to Anki's default order.
    #[must_use]
    pub const fn from_code(code: i32) -> Self {
        match code {
            0 => Self::OldestReviewedFirst,
            2 => Self::IntervalsAscending,
            3 => Self::IntervalsDescending,
            4 => Self::Lapses,
            5 => Self::Added,
            6 => Self::Due,
            7 => Self::ReverseAdded,
            8 => Self::RetrievabilityAscending,
            9 => Self::RetrievabilityDescending,
            10 => Self::RelativeOverdueness,
            _ => Self::Random,
        }
    }

    /// The name Anki's filtered deck dialog shows.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::OldestReviewedFirst => "Oldest seen first",
            Self::Random => "Random",
            Self::IntervalsAscending => "Increasing intervals",
            Self::IntervalsDescending => "Decreasing intervals",
            Self::Lapses => "Most lapses",
            Self::Added => "Order added",
            Self::Due => "Order due",
            Self::ReverseAdded => "Latest added first",
            Self::RetrievabilityAscending => "Retrievability ascending",
            Self::RetrievabilityDescending => "Retrievability descending",
            Self::RelativeOverdueness => "Relative overdueness",
        }
    }

    /// The command line spelling.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::OldestReviewedFirst => "oldest-reviewed-first",
            Self::Random => "random",
            Self::IntervalsAscending => "intervals-ascending",
            Self::IntervalsDescending => "intervals-descending",
            Self::Lapses => "lapses",
            Self::Added => "added",
            Self::Due => "due",
            Self::ReverseAdded => "reverse-added",
            Self::RetrievabilityAscending => "retrievability-ascending",
            Self::RetrievabilityDescending => "retrievability-descending",
            Self::RelativeOverdueness => "relative-overdueness",
        }
    }

    /// False for the orders that need FSRS data Ranki does not read here.
    #[must_use]
    pub const fn is_supported(self) -> bool {
        matches!(
            self,
            Self::OldestReviewedFirst
                | Self::Random
                | Self::IntervalsAscending
                | Self::IntervalsDescending
                | Self::Lapses
                | Self::Added
                | Self::Due
                | Self::ReverseAdded
        )
    }

    /// Parses a command line spelling or a numeric code.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let wanted = value.trim();
        if let Ok(code) = wanted.parse::<i32>() {
            return Some(Self::from_code(code));
        }
        Self::ALL
            .into_iter()
            .find(|order| order.slug().eq_ignore_ascii_case(wanted))
    }
}

/// One saved search in a filtered deck: what to gather, how much and in what
/// order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilteredSearchTerm {
    pub search: String,
    pub limit: u32,
    pub order: FilteredOrder,
}

/// A filtered deck definition.
///
/// `reschedule` decides whether answers change the card's real scheduling.
/// When it is off, answers are previews and the three delays decide when a
/// card comes back within the session; a zero delay means it returns home.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilteredDeck {
    pub reschedule: bool,
    pub terms: Vec<FilteredSearchTerm>,
    pub preview_again_secs: u32,
    pub preview_hard_secs: u32,
    pub preview_good_secs: u32,
}

impl Default for FilteredDeck {
    fn default() -> Self {
        Self {
            reschedule: true,
            terms: Vec::new(),
            preview_again_secs: 60,
            preview_hard_secs: 600,
            preview_good_secs: 0,
        }
    }
}

impl FilteredDeck {
    /// Anki's defaults for a new filtered deck: rescheduling on, a 60 second
    /// and a 10 minute preview delay, and a Good that returns cards home.
    #[must_use]
    pub fn new(terms: Vec<FilteredSearchTerm>) -> Self {
        let mut deck = Self::default();
        if !terms.is_empty() {
            deck.terms = terms;
        }
        deck
    }

    /// The delays a preview deck shows for again, hard and good.
    #[must_use]
    pub const fn preview_delay_secs(&self, rating: u32) -> u32 {
        match rating {
            1 => self.preview_again_secs,
            2 => self.preview_hard_secs,
            3 => self.preview_good_secs,
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FilteredDeck;
    use super::FilteredOrder;
    use super::FilteredSearchTerm;

    #[test]
    fn order_codes_round_trip() {
        for order in FilteredOrder::ALL {
            assert_eq!(FilteredOrder::from_code(order.code()), order);
            assert_eq!(FilteredOrder::parse(order.slug()), Some(order));
        }
        assert_eq!(FilteredOrder::parse("due"), Some(FilteredOrder::Due));
        assert_eq!(FilteredOrder::parse("6"), Some(FilteredOrder::Due));
        assert_eq!(FilteredOrder::parse("nonsense"), None);
    }

    #[test]
    fn defaults_match_ankis_new_filtered_deck() {
        let deck = FilteredDeck::new(vec![FilteredSearchTerm {
            search: String::from("tag:exam"),
            limit: 100,
            order: FilteredOrder::Due,
        }]);
        assert!(deck.reschedule);
        assert_eq!(deck.preview_again_secs, 60);
        assert_eq!(deck.preview_hard_secs, 600);
        assert_eq!(deck.preview_good_secs, 0);
        assert_eq!(deck.preview_delay_secs(1), 60);
        assert_eq!(deck.preview_delay_secs(3), 0);
        assert_eq!(deck.preview_delay_secs(4), 0);
    }
}
