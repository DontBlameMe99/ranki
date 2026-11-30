//! Deck collapse in the browse table: how far rows travel and how they fade.

use rune::{Spring, SpringPair, Transition};

use crate::app::State as AppState;

use super::{BrowseEntry, metrics::ROW_MIN_HEIGHT};

/// Layout spring for a deck closing in the browse table, about half the default reflow.
pub(super) const COLLAPSE_MOTION: Spring = Spring::new(0.2, 0.0);
/// Presence spring for rows leaving with a closed deck, matched to the reflow.
const COLLAPSE_EXIT_MOTION: Spring = Spring::new(0.16, 0.0);

fn under(path: &str, parent: &str) -> bool {
    path == parent
        || path
            .strip_prefix(parent)
            .is_some_and(|rest| rest.starts_with("::"))
}

/// How far each row travels toward its deck header when that header closes.
pub(super) fn collapse_offsets(state: &AppState) -> Vec<f32> {
    let entries = &state.browse.entries;
    let hits = &state.browse.hits;
    let mut groups: Vec<(usize, &str)> = Vec::new();
    let mut offsets = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let path = match entry {
            BrowseEntry::Group(group) => group.path.as_str(),
            BrowseEntry::Card { row } => {
                hits.get(*row).map_or("", |hit| hit.deck_path.as_str())
            }
        };
        while groups
            .last()
            .is_some_and(|(_, parent)| !under(path, parent))
        {
            groups.pop();
        }
        let steps = groups.last().map_or(0, |(group, _)| {
            index.saturating_sub(group.saturating_add(1))
        });
        let below = u16::try_from(steps).unwrap_or(u16::MAX);
        offsets.push(-(f32::from(below) * ROW_MIN_HEIGHT));
        if let BrowseEntry::Group(group) = entry {
            groups.push((index, &group.path));
        }
    }
    offsets
}

pub(super) fn row_exit(offset: f32) -> Transition {
    Transition::asymmetric(
        Transition::opacity(),
        Transition::offset(0.0, offset).combined(Transition::opacity()),
    )
    .springs(SpringPair::new(COLLAPSE_MOTION, COLLAPSE_EXIT_MOTION))
}
