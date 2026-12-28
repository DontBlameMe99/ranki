use std::collections::{HashMap, HashSet};
use std::mem;

use ranki_model::{Deck, DeckStats, Id};

use crate::theme;
use ranki_model::num::f32_from_usize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FoldState {
    #[default]
    Leaf,
    Collapsed,
    Expanded,
}

impl FoldState {
    pub const fn has_children(self) -> bool {
        !matches!(self, Self::Leaf)
    }
    pub const fn is_expanded(self) -> bool {
        matches!(self, Self::Expanded)
    }
}

#[derive(Clone, Debug)]
pub(super) struct DeckRow {
    pub(super) id: Option<Id>,
    pub(super) path: String,
    pub(super) name: String,
    pub(super) depth: usize,
    pub(super) stats: DeckStats,
    pub(super) fold: FoldState,
    pub(super) meta: String,
}

pub(super) fn build_rows(
    decks: &[Deck],
    stats: &[DeckStats],
    expanded: &HashSet<String>,
) -> Vec<DeckRow> {
    let mut tree = collect_nodes(decks, stats);
    roll_up_totals(&mut tree.nodes);
    flatten_rows(tree, expanded)
}

fn collect_nodes<'a>(decks: &'a [Deck], stats: &[DeckStats]) -> DeckTree<'a> {
    let mut builder = TreeBuilder {
        nodes: Vec::new(),
        during: HashMap::new(),
    };
    for (deck, stat) in decks
        .iter()
        .zip(stats.iter())
        .filter(|(deck, _)| !deck.name.is_empty())
    {
        builder.add_deck(deck, *stat);
    }
    let TreeBuilder { mut nodes, .. } = builder;
    nodes.sort_by(|left, right| left.path.cmp(&right.path));
    let mut children = vec![Vec::<usize>::new(); nodes.len()];
    let mut roots = Vec::new();
    for (position, node) in nodes.iter().enumerate() {
        let split = node.path.rsplit_once("::");
        let parent = split
            .map(|(parent_path, _)| parent_path)
            .and_then(|parent_path| node_position(&nodes, parent_path));
        match parent.and_then(|index| children.get_mut(index)) {
            Some(list) => list.push(position),
            None => roots.push(position),
        }
    }
    DeckTree {
        nodes,
        children,
        roots,
    }
}

fn deck_prefixes(name: &str) -> Vec<(&str, bool)> {
    let mut prefixes = name
        .match_indices("::")
        .filter_map(|(index, _)| name.get(..index))
        .map(|prefix| (prefix, false))
        .collect::<Vec<_>>();
    prefixes.push((name, true));
    prefixes
}

fn leaf_own(leaf: Leaf<'_>) -> DeckStats {
    if leaf.terminal {
        leaf.stat
    } else {
        DeckStats::default()
    }
}

struct TreeBuilder<'a> {
    nodes: Vec<Node<'a>>,
    during: HashMap<&'a str, usize>,
}

#[derive(Clone, Copy)]
struct Leaf<'a> {
    deck: &'a Deck,
    stat: DeckStats,
    prefix: &'a str,
    terminal: bool,
}

impl<'a> TreeBuilder<'a> {
    fn add_deck(&mut self, deck: &'a Deck, stat: DeckStats) {
        for (prefix, leaf) in deck_prefixes(&deck.name) {
            self.add_node(Leaf {
                deck,
                stat,
                prefix,
                terminal: leaf,
            });
        }
    }

    fn add_node(&mut self, leaf: Leaf<'a>) {
        match self.during.get(leaf.prefix).copied() {
            Some(position) if leaf.terminal => self.attach_leaf(position, leaf),
            Some(_) => {}
            None => {
                let position = self.nodes.len();
                self.nodes.push(Node {
                    path: leaf.prefix.to_owned(),
                    deck: leaf.terminal.then_some(leaf.deck),
                    own: leaf_own(leaf),
                    total: DeckStats::default(),
                });
                let _ = self.during.insert(leaf.prefix, position);
            }
        }
    }

    fn attach_leaf(&mut self, position: usize, leaf: Leaf<'a>) {
        if let Some(node) = self.nodes.get_mut(position)
            && node.deck.is_none()
        {
            node.deck = Some(leaf.deck);
            node.own = leaf.stat;
        }
    }
}

const fn node_total(node: &Node<'_>) -> DeckStats {
    if node.deck.is_some() {
        node.own
    } else {
        node.total
    }
}

struct DeckTree<'a> {
    nodes: Vec<Node<'a>>,
    children: Vec<Vec<usize>>,
    roots: Vec<usize>,
}

fn roll_up_totals(nodes: &mut [Node<'_>]) {
    for position in (0..nodes.len()).rev() {
        let total = nodes
            .get(position)
            .map_or_else(DeckStats::default, node_total);
        if let Some(node) = nodes.get_mut(position) {
            node.total = total;
        }
        let split = nodes
            .get(position)
            .and_then(|node| node.path.rsplit_once("::"));
        let parent = split
            .map(|(parent_path, _)| parent_path)
            .and_then(|parent_path| node_position(nodes, parent_path));
        if let Some(node) = parent.and_then(|index| nodes.get_mut(index)) {
            add_stats(&mut node.total, total);
        }
    }
}

fn node_position(nodes: &[Node<'_>], path: &str) -> Option<usize> {
    nodes
        .binary_search_by(|candidate| candidate.path.as_str().cmp(path))
        .ok()
}

fn flatten_rows(
    tree: DeckTree<'_>,
    expanded: &HashSet<String>,
) -> Vec<DeckRow> {
    let DeckTree {
        mut nodes,
        children,
        roots,
    } = tree;
    let mut rows = Vec::new();
    let mut stack = roots
        .into_iter()
        .rev()
        .map(|position| (position, 0usize))
        .collect::<Vec<_>>();
    while let Some((position, depth)) = stack.pop() {
        let has_children =
            children.get(position).is_some_and(|list| !list.is_empty());
        let Some(node) = nodes.get_mut(position) else {
            continue;
        };
        let path = mem::take(&mut node.path);
        let expanded_here = expanded.contains(&path);
        let name = path.rsplit("::").next().unwrap_or(&path).to_owned();
        let id = node.deck.map(|deck| deck.id);
        let stats = node.total;
        if expanded_here && let Some(list) = children.get(position) {
            push_children(&mut stack, list, depth);
        }
        rows.push(DeckRow {
            id,
            path,
            name,
            depth,
            stats,
            fold: if !has_children {
                FoldState::Leaf
            } else if expanded_here {
                FoldState::Expanded
            } else {
                FoldState::Collapsed
            },
            meta: theme::counted(stats.total_cards, "card"),
        });
    }
    rows
}

fn push_children(
    stack: &mut Vec<(usize, usize)>,
    list: &[usize],
    depth: usize,
) {
    for child in list.iter().rev() {
        stack.push((*child, depth.saturating_add(1)));
    }
}

struct Node<'a> {
    pub(super) path: String,
    deck: Option<&'a Deck>,
    own: DeckStats,
    total: DeckStats,
}

pub(super) const fn add_stats(total: &mut DeckStats, value: DeckStats) {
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

const FORECAST_STUB: f32 = 5.0;

pub(super) fn forecast_height(count: usize) -> f32 {
    f32_from_usize(count.saturating_mul(6).min(126)).max(FORECAST_STUB)
}

pub(super) fn forecast_segments(count: usize, done: usize) -> (f32, f32) {
    let total = count.saturating_add(done);
    if total == 0 {
        return (FORECAST_STUB, 0.0);
    }
    let height = forecast_height(total);
    let done_height = height * f32_from_usize(done) / f32_from_usize(total);
    (height - done_height, done_height)
}
