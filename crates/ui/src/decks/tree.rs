//! Deck tree: folds stored deck paths into rows with rolled-up totals.

use std::collections::{HashMap, HashSet};

use ranki_model::{Deck, DeckStats, Id};

/// One explicit deck-table row, including virtual `A::B` parents.
#[derive(Clone, Debug)]
pub(super) struct DeckRow {
    pub(super) id: Option<Id>,
    pub(super) path: String,
    pub(super) name: String,
    pub(super) depth: usize,
    pub(super) stats: DeckStats,
    pub(super) has_children: bool,
    pub(super) expanded: bool,
    pub(super) meta: String,
}

pub(super) fn build_rows(
    decks: &[Deck],
    stats: &[DeckStats],
    expanded: &HashSet<String>,
) -> Vec<DeckRow> {
    let mut tree = collect_nodes(decks, stats);
    roll_up_totals(&mut tree.nodes, &tree.positions);
    flatten_rows(&tree, expanded)
}

fn collect_nodes<'a>(decks: &'a [Deck], stats: &[DeckStats]) -> DeckTree<'a> {
    let mut nodes = Vec::<Node>::new();
    let mut during = HashMap::<&'a str, usize>::new();
    for (deck, stat) in decks.iter().zip(stats.iter()) {
        if deck.name.is_empty() {
            continue;
        }
        let mut prefix_end = 0usize;
        let mut segments = deck.name.split("::").peekable();
        while let Some(segment) = segments.next() {
            if prefix_end > 0 {
                prefix_end = prefix_end.saturating_add(2);
            }
            prefix_end = prefix_end.saturating_add(segment.len());
            let Some(prefix) = deck.name.get(..prefix_end) else {
                break;
            };
            let leaf = segments.peek().is_none();
            match during.get(prefix).copied() {
                Some(position) if leaf => {
                    if let Some(node) = nodes.get_mut(position)
                        && node.deck.is_none()
                    {
                        node.deck = Some(deck);
                        node.own = *stat;
                    }
                }
                Some(_) => {}
                None => {
                    let position = nodes.len();
                    nodes.push(Node {
                        path: prefix.to_owned(),
                        deck: leaf.then_some(deck),
                        own: if leaf { *stat } else { DeckStats::default() },
                        total: DeckStats::default(),
                    });
                    let _ = during.insert(prefix, position);
                }
            }
        }
    }
    nodes.sort_by(|left, right| left.path.cmp(&right.path));
    let positions: HashMap<String, usize> = nodes
        .iter()
        .enumerate()
        .map(|(position, node)| (node.path.clone(), position))
        .collect();
    let mut children = vec![Vec::<usize>::new(); nodes.len()];
    let mut roots = Vec::new();
    for (position, node) in nodes.iter().enumerate() {
        let parent = node
            .path
            .rsplit_once("::")
            .and_then(|(parent, _)| positions.get(parent).copied());
        match parent.and_then(|parent| children.get_mut(parent)) {
            Some(list) => list.push(position),
            None => roots.push(position),
        }
    }
    DeckTree {
        nodes,
        positions,
        children,
        roots,
    }
}

struct DeckTree<'a> {
    nodes: Vec<Node<'a>>,
    positions: HashMap<String, usize>,
    children: Vec<Vec<usize>>,
    roots: Vec<usize>,
}

fn roll_up_totals(nodes: &mut [Node<'_>], positions: &HashMap<String, usize>) {
    for position in (0..nodes.len()).rev() {
        let total = nodes.get(position).map_or(DeckStats::default(), |node| {
            if node.deck.is_some() {
                node.own
            } else {
                node.total
            }
        });
        if let Some(node) = nodes.get_mut(position) {
            node.total = total;
        }
        let parent = nodes
            .get(position)
            .and_then(|node| node.path.rsplit_once("::"))
            .and_then(|(parent, _)| positions.get(parent).copied());
        if let Some(node) = parent.and_then(|parent| nodes.get_mut(parent)) {
            add_stats(&mut node.total, total);
        }
    }
}

fn flatten_rows(
    tree: &DeckTree<'_>,
    expanded: &HashSet<String>,
) -> Vec<DeckRow> {
    let mut rows = Vec::new();
    let mut stack = tree
        .roots
        .iter()
        .rev()
        .map(|position| (*position, 0usize))
        .collect::<Vec<_>>();
    while let Some((position, depth)) = stack.pop() {
        let Some(node) = tree.nodes.get(position) else {
            continue;
        };
        let has_children = tree
            .children
            .get(position)
            .is_some_and(|list| !list.is_empty());
        let name = node
            .path
            .rsplit("::")
            .next()
            .unwrap_or(&node.path)
            .to_owned();
        rows.push(DeckRow {
            id: node.deck.map(|deck| deck.id),
            path: node.path.clone(),
            name,
            depth,
            stats: node.total,
            has_children,
            expanded: expanded.contains(&node.path),
            meta: crate::theme::counted(node.total.total_cards, "card"),
        });
        if expanded.contains(&node.path)
            && let Some(list) = tree.children.get(position)
        {
            for child in list.iter().rev() {
                stack.push((*child, depth.saturating_add(1)));
            }
        }
    }
    rows
}

struct Node<'a> {
    pub(super) path: String,
    deck: Option<&'a Deck>,
    own: DeckStats,
    total: DeckStats,
}

pub(super) fn add_stats(total: &mut DeckStats, value: DeckStats) {
    total.new_cards = total.new_cards.saturating_add(value.new_cards);
    total.learning_cards =
        total.learning_cards.saturating_add(value.learning_cards);
    total.review_cards = total.review_cards.saturating_add(value.review_cards);
    total.total_cards = total.total_cards.saturating_add(value.total_cards);
}

pub(super) const fn due_total(stats: DeckStats) -> usize {
    stats
        .new_cards
        .saturating_add(stats.learning_cards)
        .saturating_add(stats.review_cards)
}

/// Shortest a forecast bar gets, so a day with nothing due keeps its stub.
/// Tracks `statistics::chart::MIN_BAR`, the stub the statistics charts use.
const FORECAST_STUB: f32 = 5.0;

#[expect(
    clippy::cast_precision_loss,
    reason = "forecast bar heights fit in f32"
)]
pub(super) fn forecast_height(count: usize) -> f32 {
    (count.saturating_mul(6).min(126) as f32).max(FORECAST_STUB)
}

/// Splits one bar into the height still due and the height already done today,
/// keeping the pair summing to the bar for their total.
#[expect(
    clippy::cast_precision_loss,
    reason = "forecast bar heights fit in f32"
)]
pub(super) fn forecast_segments(count: usize, done: usize) -> (f32, f32) {
    let total = count.saturating_add(done);
    if total == 0 {
        return (FORECAST_STUB, 0.0);
    }
    let height = forecast_height(total);
    let done_height = height * done as f32 / total as f32;
    (height - done_height, done_height)
}
