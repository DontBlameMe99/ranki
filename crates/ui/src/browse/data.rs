//! Search results, table grouping, and plain-text card labels.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use ranki_model::{
    BrowseCard, Card, CardQueue, CardType, Deck, Id, Note, NoteModel, RevLog,
};

use crate::{
    app::{State as AppState, now_secs},
    card_view, theme,
};

/// One search match, before its card and note are read.
#[derive(Clone, Debug)]
pub struct BrowseHit {
    pub card_id: Id,
    pub deck_path: String,
    pub sort_field: String,
    pub due_key: i64,
    pub interval: i32,
    pub reps: u32,
}

/// One prepared result row, shared by the table and the detail panel.
#[expect(
    clippy::struct_excessive_bools,
    reason = "occlusion and leech are independent row marks"
)]
#[derive(Clone, Debug)]
pub struct BrowserRow {
    pub note: Note,
    pub deck: String,
    pub queue: CardQueue,
    pub preview: String,
    pub question: String,
    pub tags: Vec<String>,
    pub due: String,
    pub model: String,
    pub ordinal: u16,
    /// True when the row's note draws image-occlusion masks.
    pub occlusion: bool,
    /// True when the note carries the tag review adds to a leech.
    pub leech: bool,
    pub reps: u32,
    pub lapses: u32,
    pub factor: u32,
    pub interval: i32,
    /// The stored due value before it was labelled for the table.
    pub due_raw: i64,
    pub card_type: CardType,
    /// Unix seconds of the newest revlog row, when the card has one.
    pub last_review_secs: Option<i64>,
    /// The card's most recent revlog rows, newest first.
    pub history: Vec<RevLog>,
}

/// One expandable deck in the browse table.
#[expect(
    clippy::struct_excessive_bools,
    reason = "children and open state are independent row properties"
)]
#[derive(Clone, Debug)]
pub struct BrowseGroup {
    pub path: String,
    /// The deck this group is, or nothing for a parent the cards sit under
    /// that has no deck of its own. The deck menu acts on it.
    pub deck_id: Option<Id>,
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

/// Rows beyond the visible range that stay loaded in each direction.
pub(super) const ROW_OVERSCAN: usize = 16;

/// The tag review adds to a note when one of its cards becomes a leech.
pub(super) const LEECH_TAG: &str = "leech";

/// Loads the requested cards and notes in one store call. Returns whether every
/// requested row is available after the call.
pub(super) fn load_rows(state: &mut AppState, needed: &[Id]) -> bool {
    if needed.is_empty() {
        return true;
    }
    let Ok(loaded) = state.store.cards_with_notes(needed) else {
        return false;
    };
    let deck_names = state
        .decks
        .iter()
        .map(|deck| (deck.id, deck.name.as_str()))
        .collect::<HashMap<_, _>>();
    let models = state
        .models
        .iter()
        .map(|model| (model.id, model))
        .collect::<HashMap<_, _>>();
    let needed_ids: Vec<Id> = loaded.iter().map(|(card, _)| card.id).collect();
    // A failed history read must not cache the row as if it had no
    // history, or the detail panel would keep showing blanks on retry.
    let Ok(mut histories) = state.store.card_histories(&needed_ids, 5) else {
        return false;
    };
    let Ok(last_reviews) = state.store.last_reviews(&needed_ids) else {
        return false;
    };
    let today = state
        .store
        .timing(now_secs())
        .map_or(0, |timing| i64::from(timing.days_elapsed));
    let rows = &mut state.browse.rows;
    for (card, note) in loaded {
        if let Some(mut row) =
            browser_row(&card, &note, &deck_names, &models, today)
        {
            row.history = histories.remove(&card.id).unwrap_or_default();
            row.last_review_secs = last_reviews.get(&card.id).copied();
            let _ = rows.insert(card.id, row);
        }
    }
    needed.iter().all(|id| rows.contains_key(id))
}

/// Loads card rows for the entries the virtual table shows, plus an overscan
/// window, and remembers the range so expanding a deck can load the rows it
/// reveals. The selected card and an open menu's card stay cached wherever
/// they scroll.
pub(super) fn load_visible_rows(
    state: &mut AppState,
    range: Range<usize>,
) -> bool {
    state.browse.visible = range.clone();
    let expanded = range.start.saturating_sub(ROW_OVERSCAN)
        ..range
            .end
            .saturating_add(ROW_OVERSCAN)
            .min(state.browse.entries.len());
    let Some(entries) = state.browse.entries.get(expanded) else {
        return false;
    };
    let keep = {
        let mut keep = entries
            .iter()
            .filter_map(|entry| match entry {
                BrowseEntry::Card { row } => {
                    state.browse.hits.get(*row).map(|hit| hit.card_id)
                }
                BrowseEntry::Group(_) => None,
            })
            .collect::<HashSet<_>>();
        for id in pinned_rows(state) {
            let _ = keep.insert(id);
        }
        keep
    };
    let needed = keep
        .iter()
        .filter(|id| !state.browse.rows.contains_key(id))
        .copied()
        .collect::<Vec<_>>();
    if needed.is_empty() {
        state.browse.rows.retain(|id, _| keep.contains(id));
        return false;
    }
    if !load_rows(state, &needed) {
        state.browse.error = Some(String::from("Could not load some cards"));
        return true;
    }
    state.browse.rows.retain(|id, _| keep.contains(id));
    true
}

/// Loads one card when keyboard selection moves past the loaded window.
pub(super) fn ensure_card_loaded(state: &mut AppState, id: Id) -> bool {
    if state.browse.rows.contains_key(&id) {
        return false;
    }
    if !load_rows(state, &[id]) {
        state.browse.error = Some(String::from("Could not load some cards"));
    }
    true
}

fn pinned_rows(state: &AppState) -> Vec<Id> {
    let mut pinned = state
        .browse
        .selection
        .primary()
        .map_or_else(Vec::new, |id| vec![*id]);
    if let Some(id) = state.browse.menu.as_ref().map(|menu| menu.id) {
        pinned.push(id);
    }
    pinned
}
/// The column `sort` reads out of one search hit.
const fn sort_key(
    card: &BrowseCard,
    sort: super::BrowseSort,
) -> (i64, i32, u32) {
    match sort {
        super::BrowseSort::Field => (0, 0, 0),
        super::BrowseSort::Due => (card.due_key, 0, 0),
        super::BrowseSort::Interval => (0, card.interval, 0),
        super::BrowseSort::Reps => (0, 0, card.reps),
    }
}

/// Sorts by the chosen column, then id, so the table order is stable. The
/// default sorts by the note's sort field.
pub(super) fn sort_browse_cards(
    cards: &mut [BrowseCard],
    sort: super::BrowseSort,
    descending: bool,
) {
    cards.sort_by(|left, right| {
        let key = match sort {
            super::BrowseSort::Field => left
                .sort_field
                .cmp(&right.sort_field)
                .then_with(|| sort_key(left, sort).cmp(&sort_key(right, sort))),
            super::BrowseSort::Due
            | super::BrowseSort::Interval
            | super::BrowseSort::Reps => {
                sort_key(left, sort).cmp(&sort_key(right, sort))
            }
        };
        let ordered = if descending { key.reverse() } else { key };
        ordered.then_with(|| left.card_id.cmp(&right.card_id))
    });
}

/// Sorts hits already on screen by the chosen column, for a header click
/// that needs no new search.
pub(super) fn sort_hits(
    hits: &mut [BrowseHit],
    sort: super::BrowseSort,
    descending: bool,
) {
    hits.sort_by(|left, right| {
        let key = match sort {
            super::BrowseSort::Field => left.sort_field.cmp(&right.sort_field),
            super::BrowseSort::Due => left.due_key.cmp(&right.due_key),
            super::BrowseSort::Interval => left.interval.cmp(&right.interval),
            super::BrowseSort::Reps => left.reps.cmp(&right.reps),
        };
        let ordered = if descending { key.reverse() } else { key };
        ordered.then_with(|| left.card_id.cmp(&right.card_id))
    });
}

/// Builds the visible lines: deck groups and, for open groups, their cards.
pub(super) fn build_browse_entries(
    hits: &[BrowseHit],
    expanded: &HashSet<String>,
    decks: &[Deck],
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
    let mut deck_ids: HashMap<&str, Id> = HashMap::with_capacity(decks.len());
    for deck in decks {
        let _ = deck_ids.insert(deck.name.as_str(), deck.id);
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
            deck_id: deck_ids.get(path.as_str()).copied(),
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

/// Opens `path` and every deck above it, so the row of a card it holds is on
/// screen.
pub(super) fn expand_path(expanded: &mut HashSet<String>, path: &str) {
    let _ = expanded.insert(path.to_owned());
    for (index, _) in path.match_indices("::") {
        let _ = expanded.insert(path[..index].to_owned());
    }
}

/// Builds the row both the table and the detail panel read from.
#[expect(
    clippy::too_many_arguments,
    reason = "a row is built from one card, note, and two cached lookup maps"
)]
pub(super) fn browser_row(
    card: &Card,
    note: &Note,
    decks: &HashMap<Id, &str>,
    models: &HashMap<Id, &NoteModel>,
    today: i64,
) -> Option<BrowserRow> {
    let model = *models.get(&note.model_id)?;
    let deck = decks.get(&card.deck_id).map_or_else(
        || format!("Deck {}", card.deck_id),
        |name| (*name).to_owned(),
    );
    let question = front_text(model, note, card.ordinal);
    let tags = note
        .tags
        .iter()
        .filter(|tag| !tag.trim().is_empty())
        .cloned()
        .collect();
    let leech = note
        .tags
        .iter()
        .any(|tag| tag.trim().eq_ignore_ascii_case(LEECH_TAG));
    Some(BrowserRow {
        note: note.clone(),
        deck,
        queue: card.queue,
        preview: question.clone(),
        question,
        tags,
        due: due_label(card, today),
        model: model.name.clone(),
        ordinal: card.ordinal,
        occlusion: model.is_image_occlusion(),
        leech,
        reps: card.reps,
        lapses: card.lapses,
        factor: card.factor,
        interval: card.interval,
        due_raw: card.due,
        card_type: card.card_type,
        last_review_secs: None,
        history: Vec::new(),
    })
}

/// The rendered question is the first field for ordinary notes and the active
/// cloze for cloze notes. Image occlusion cards name their picture, because
/// their first field holds masks rather than text.
fn front_text(model: &NoteModel, note: &Note, ordinal: u16) -> String {
    if model.is_image_occlusion() {
        return occlusion_image_name(note);
    }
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

/// File name of the image an occlusion note draws its masks over.
fn occlusion_image_name(note: &Note) -> String {
    note.fields
        .iter()
        .find_map(|field| {
            card_view::media_refs(field)
                .into_iter()
                .find(|media| media.kind == card_view::MediaKind::Image)
        })
        .map_or_else(|| String::from("Image"), |media| media.name)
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

/// Strips markup and collapses whitespace in card text.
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

/// Short status of a card in the browser table. Review cards label from
/// how many collection days are left until their due day, which Set Due
/// Date can move without changing the interval the card keeps.
fn due_label(card: &Card, today: i64) -> String {
    match card.queue {
        CardQueue::Review => {
            let days = card.due.saturating_sub(today);
            if days <= 0 {
                String::from("Today")
            } else {
                theme::interval_label(i32::try_from(days).unwrap_or(i32::MAX))
            }
        }
        CardQueue::Suspended
        | CardQueue::Buried
        | CardQueue::ManuallyBuried
        | CardQueue::Preview => String::from("-"),
        CardQueue::New | CardQueue::Learning | CardQueue::DayLearning => {
            String::from("Today")
        }
    }
}
