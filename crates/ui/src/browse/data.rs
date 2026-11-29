//! Search results, table grouping, and plain-text card labels.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use ranki_model::{BrowseCard, Card, CardQueue, Deck, Id, Note, NoteModel};

use crate::{app::State as AppState, card_view, theme};

pub(super) const GROUP_HEIGHT: f32 = 48.0;
pub(super) const CARD_HEIGHT: f32 = 52.0;
pub(super) const TABLE_MIN_HEIGHT: f32 = 140.0;
pub(super) const ACTION_WIDTH: f32 = 30.0;
pub(super) const DECK_COLUMN: f32 = 105.0;
pub(super) const DUE_COLUMN: f32 = 50.0;
pub(super) const PREVIEW_WIDTH: f32 = 320.0;
pub(super) const STACKED_DETAIL_HEIGHT: f32 = 220.0;

/// One search match, before its card and note are read.
#[derive(Clone, Debug)]
pub struct BrowseHit {
    pub card_id: Id,
    pub deck_path: String,
}

/// One prepared result row, shared by the table and the detail panel.
#[derive(Clone, Debug)]
pub struct BrowserRow {
    pub note: Note,
    pub deck: String,
    pub preview: String,
    pub due: String,
    pub model: String,
}

/// One expandable deck in the browse table.
#[expect(
    clippy::struct_excessive_bools,
    reason = "children and open state are independent row properties"
)]
#[derive(Clone, Debug)]
pub struct BrowseGroup {
    pub path: String,
    pub count: usize,
    pub has_children: bool,
    pub expanded: bool,
}

/// One visible line of the grouped browse table.
#[derive(Clone, Debug)]
pub enum BrowseEntry {
    Group(BrowseGroup),
    Card { row: usize },
}

/// Loads the requested cards and notes in one store call.
pub(super) fn load_rows(state: &mut AppState, needed: &[Id]) -> bool {
    if needed.is_empty() {
        return false;
    }
    let loaded = state.store.cards_with_notes(needed).unwrap_or_default();
    let decks = &state.decks;
    let models = &state.models;
    let rows = &mut state.browse.rows;
    for (card, note) in loaded {
        if let Some(row) = browser_row(&card, &note, decks, models) {
            let _ = rows.insert(card.id, row);
        }
    }
    needed.iter().any(|id| !rows.contains_key(id))
}

/// Loads card rows for the entries the virtual table shows, and remembers the
/// range so expanding a deck can load the rows it reveals.
pub(super) fn load_visible_rows(
    state: &mut AppState,
    range: Range<usize>,
) -> bool {
    state.browse.visible = range.clone();
    let needed = {
        let Some(entries) = state.browse.entries.get(range) else {
            return false;
        };
        entries
            .iter()
            .filter_map(|entry| match entry {
                BrowseEntry::Card { row } => {
                    state.browse.hits.get(*row).map(|hit| hit.card_id)
                }
                BrowseEntry::Group(_) => None,
            })
            .filter(|id| !state.browse.rows.contains_key(id))
            .collect::<Vec<_>>()
    };
    if needed.is_empty() {
        return false;
    }
    let missing = load_rows(state, &needed);
    if missing {
        state.browse.error = Some(String::from("Could not load some cards"));
    }
    true
}

/// Loads one card when keyboard selection moves past the loaded window.
pub(super) fn ensure_card_loaded(state: &mut AppState, id: Id) -> bool {
    if state.browse.rows.contains_key(&id) {
        return false;
    }
    let missing = load_rows(state, &[id]);
    if missing {
        state.browse.error = Some(String::from("Could not load some cards"));
    }
    true
}

/// Sorts by the note's sort field, then id, so the table order is stable.
pub(super) fn sort_browse_cards(cards: &mut [BrowseCard]) {
    cards.sort_by(|left, right| {
        left.sort_field
            .cmp(&right.sort_field)
            .then_with(|| left.card_id.cmp(&right.card_id))
    });
}

/// Paths from the root down to each matching card's deck. A search opens
/// exactly these groups, so matches are visible without extra clicks.
pub(super) fn browse_expand_paths(hits: &[BrowseHit]) -> HashSet<String> {
    let mut paths = HashSet::new();
    for hit in hits {
        let path = hit.deck_path.as_str();
        let _ = paths.insert(path.to_owned());
        for (index, _) in path.match_indices("::") {
            let _ = paths.insert(path[..index].to_owned());
        }
    }
    paths
}

/// Builds the visible lines: deck groups and, for open groups, their cards.
pub(super) fn build_browse_entries(
    hits: &[BrowseHit],
    expanded: &HashSet<String>,
) -> Vec<BrowseEntry> {
    let mut cards_by_path: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, hit) in hits.iter().enumerate() {
        cards_by_path
            .entry(hit.deck_path.as_str())
            .or_default()
            .push(index);
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for (path, cards) in &cards_by_path {
        let _ = counts.insert(*path, cards.len());
    }
    for (path, cards) in &cards_by_path {
        for (index, _) in path.match_indices("::") {
            let count = counts.entry(&path[..index]).or_insert(0);
            *count = count.saturating_add(cards.len());
        }
    }
    let mut paths = cards_by_path
        .keys()
        .map(|path| (*path).to_owned())
        .collect::<HashSet<_>>();
    for path in cards_by_path.keys() {
        for (index, _) in path.match_indices("::") {
            let _ = paths.insert(path[..index].to_owned());
        }
    }
    let mut children: HashMap<String, Vec<String>> = HashMap::new();
    let mut roots = Vec::new();
    for path in paths {
        match path.rsplit_once("::") {
            Some((parent, _)) => children
                .entry(parent.to_owned())
                .or_default()
                .push(path.clone()),
            None => roots.push(path),
        }
    }
    roots.sort();
    for siblings in children.values_mut() {
        siblings.sort();
    }
    let mut entries = Vec::with_capacity(hits.len().saturating_mul(2));
    let mut stack = roots.into_iter().rev().collect::<Vec<_>>();
    while let Some(path) = stack.pop() {
        let cards = cards_by_path
            .get(path.as_str())
            .cloned()
            .unwrap_or_default();
        let has_children = children.contains_key(&path);
        let open = expanded.contains(&path);
        entries.push(BrowseEntry::Group(BrowseGroup {
            path: path.clone(),
            count: counts.get(path.as_str()).copied().unwrap_or(0),
            has_children,
            expanded: open,
        }));
        if !open {
            continue;
        }
        for index in cards {
            entries.push(BrowseEntry::Card { row: index });
        }
        if let Some(kids) = children.get(&path) {
            stack.extend(kids.iter().rev().cloned());
        }
    }
    entries
}

/// Builds the row both the table and the detail panel read from.
#[expect(
    clippy::too_many_arguments,
    reason = "a row is built from one card, note, and cached name list"
)]
pub(super) fn browser_row(
    card: &Card,
    note: &Note,
    decks: &[Deck],
    models: &[NoteModel],
) -> Option<BrowserRow> {
    let model = models.iter().find(|model| model.id == note.model_id)?;
    let deck = decks
        .iter()
        .find(|deck| deck.id == card.deck_id)
        .map_or_else(
            || format!("Deck {}", card.deck_id),
            |deck| deck.name.clone(),
        );
    let front = front_text(model, note, card.ordinal);
    let preview = preview_line(&front);
    Some(BrowserRow {
        note: note.clone(),
        deck,
        preview,
        due: due_label(card),
        model: model.name.clone(),
    })
}

/// The rendered question is the first field for ordinary notes and the active
/// cloze for cloze notes.
fn front_text(model: &NoteModel, note: &Note, ordinal: u16) -> String {
    let raw = note.fields.first().map_or("", String::as_str);
    let text = if model.is_cloze() {
        cloze_text(raw, ordinal.saturating_add(1))
    } else {
        raw.to_owned()
    };
    let plain = plain_text(&text);
    if !plain.trim().is_empty() {
        return plain;
    }
    // An image-only front names the picture instead of showing a blank row.
    card_view::media_refs(&text)
        .into_iter()
        .next()
        .map_or(plain, |media| media.name)
}

fn cloze_text(raw: &str, active: u16) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("{{c") {
        out.push_str(&rest[..start]);
        let after = &rest[start.saturating_add(3)..];
        let Some(digits) = after.find("::") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let Some(number) = after[..digits].parse::<u16>().ok() else {
            out.push_str(&rest[start..]);
            return out;
        };
        let body = &after[digits.saturating_add(2)..];
        let Some(end) = body.find("}}") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let answer = body[..end]
            .split_once("::")
            .map_or(&body[..end], |(value, _)| value);
        if number == active {
            out.push_str("[...]");
        } else {
            out.push_str(answer);
        }
        rest = &body[end.saturating_add(2)..];
    }
    out.push_str(rest);
    out
}

/// Strips markup and collapses whitespace so card fields fit one table line.
pub(super) fn plain_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Flattens rendered card text into a single bounded table cell.
fn preview_line(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= 120 {
        return flat;
    }
    let mut short = flat.chars().take(117).collect::<String>();
    short.push_str("...");
    short
}

/// Short status of a card in the browser table.
fn due_label(card: &Card) -> String {
    match card.queue {
        CardQueue::Review => theme::interval_label(card.interval),
        CardQueue::Suspended
        | CardQueue::Buried
        | CardQueue::ManuallyBuried
        | CardQueue::Preview => String::from("-"),
        CardQueue::New | CardQueue::Learning | CardQueue::DayLearning => {
            String::from("Today")
        }
    }
}
