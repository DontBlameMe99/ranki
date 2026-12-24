use std::collections::{HashMap, HashSet};
use std::ops::Range;

use ranki_model::{
    BrowseCard, Card, CardQueue, CardType, Deck, Id, Note, NoteModel,
};

use crate::{
    app::{State as AppState, now_secs},
    card_view, theme,
};

#[derive(Clone, Debug)]
pub struct BrowseHit {
    pub card_id: Id,
    pub deck_path: String,
    pub sort_field: String,
    pub due_key: i64,
    pub interval: i32,
    pub reps: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroupState {
    #[default]
    Leaf,
    Collapsed,
    Expanded,
}

impl GroupState {
    pub const fn has_children(self) -> bool {
        !matches!(self, Self::Leaf)
    }
    pub const fn is_expanded(self) -> bool {
        matches!(self, Self::Expanded)
    }
}

#[derive(Clone, Debug)]
pub struct BrowserRow {
    pub note: Note,
    pub deck: String,
    pub queue: CardQueue,
    pub question: String,
    pub tags: Vec<String>,
    pub due: String,
    pub model: String,
    pub ordinal: u16,
    pub occlusion: bool,
    pub reps: u32,
    pub lapses: u32,
    pub factor: u32,
    pub interval: i32,
    pub due_raw: i64,
    pub card_type: CardType,
    pub last_review_secs: Option<i64>,
}

impl BrowserRow {
    #[must_use]
    pub fn is_leech(&self) -> bool {
        self.tags
            .iter()
            .any(|tag| tag.trim().eq_ignore_ascii_case(LEECH_TAG))
    }
}

#[derive(Clone, Debug)]
pub struct BrowseGroup {
    pub path: String,
    pub deck_id: Option<Id>,
    pub count: usize,
    pub state: GroupState,
}

#[derive(Clone, Debug)]
pub enum BrowseEntry {
    Group(BrowseGroup),
    Card { row: usize },
}

pub(super) const ROW_OVERSCAN: usize = 16;

pub(super) const LEECH_TAG: &str = "leech";

pub(super) fn load_rows(state: &mut AppState, needed: &[Id]) -> bool {
    state.ui_browse_data_load_rows(needed)
}

pub(super) fn load_visible_rows(
    state: &mut AppState,
    range: Range<usize>,
) -> bool {
    state.ui_browse_data_load_visible_rows(range)
}

pub(super) fn ensure_card_loaded(state: &mut AppState, id: Id) -> bool {
    state.ui_browse_data_ensure_card_loaded(id)
}

fn pinned_rows(state: &AppState) -> Vec<Id> {
    state.ui_browse_data_pinned_rows()
}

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
            state: if !has_children {
                GroupState::Leaf
            } else if open {
                GroupState::Expanded
            } else {
                GroupState::Collapsed
            },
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

pub(super) fn expand_path(expanded: &mut HashSet<String>, path: &str) {
    let _ = expanded.insert(path.to_owned());
    for (index, _) in path.match_indices("::") {
        let _ = expanded.insert(path[..index].to_owned());
    }
}

struct RowCatalog<'a> {
    decks: &'a HashMap<Id, &'a str>,
    models: &'a HashMap<Id, &'a NoteModel>,
    today: i64,
}

impl RowCatalog<'_> {
    fn row(&self, card: &Card, note: &Note) -> Option<BrowserRow> {
        let model = *self.models.get(&note.model_id)?;
        let deck = self.decks.get(&card.deck_id).map_or_else(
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
        Some(BrowserRow {
            note: note.clone(),
            deck,
            queue: card.queue,
            question,
            tags,
            due: due_label(card, self.today),
            model: model.name.clone(),
            ordinal: card.ordinal,
            occlusion: model.is_image_occlusion(),
            reps: card.reps,
            lapses: card.lapses,
            factor: card.factor,
            interval: card.interval,
            due_raw: card.due,
            card_type: card.card_type,
            last_review_secs: None,
        })
    }
}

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
    card_view::media_refs(&text)
        .into_iter()
        .next()
        .map_or(plain, |media| media.name)
}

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

impl AppState {
    pub(super) fn ui_browse_data_ensure_card_loaded(&mut self, id: Id) -> bool {
        if self.browse.rows.contains_key(&id) {
            return false;
        }
        if !load_rows(self, &[id]) {
            self.browse.error = Some(String::from("Could not load some cards"));
        }
        true
    }

    pub(super) fn ui_browse_data_load_rows(&mut self, needed: &[Id]) -> bool {
        if needed.is_empty() {
            return true;
        }
        let Ok(loaded) = self.store.cards_with_notes(needed) else {
            return false;
        };
        let deck_names = self
            .decks
            .iter()
            .map(|deck| (deck.id, deck.name.as_str()))
            .collect::<HashMap<_, _>>();
        let models = self
            .models
            .iter()
            .map(|model| (model.id, model))
            .collect::<HashMap<_, _>>();
        let needed_ids: Vec<Id> =
            loaded.iter().map(|(card, _)| card.id).collect();
        let Ok(last_reviews) = self.store.last_reviews(&needed_ids) else {
            return false;
        };
        let today = self
            .store
            .timing(now_secs())
            .map_or(0, |timing| i64::from(timing.days_elapsed));
        let catalog = RowCatalog {
            decks: &deck_names,
            models: &models,
            today,
        };
        let rows: Vec<_> = loaded
            .into_iter()
            .filter_map(|(card, note)| {
                let mut row = catalog.row(&card, &note)?;
                row.last_review_secs = last_reviews.get(&card.id).copied();
                Some((card.id, row))
            })
            .collect();
        self.browse.rows.extend(rows);
        needed.iter().all(|id| self.browse.rows.contains_key(id))
    }

    pub(super) fn ui_browse_data_load_visible_rows(
        &mut self,
        range: Range<usize>,
    ) -> bool {
        self.browse.visible = range.clone();
        let expanded = range.start.saturating_sub(ROW_OVERSCAN)
            ..range
                .end
                .saturating_add(ROW_OVERSCAN)
                .min(self.browse.entries.len());
        let Some(entries) = self.browse.entries.get(expanded) else {
            return false;
        };
        let mut keep: HashSet<Id> = entries
            .iter()
            .filter_map(|entry| entry_card_id(entry, &self.browse.hits))
            .collect();
        for id in pinned_rows(self) {
            let _ = keep.insert(id);
        }
        let needed = keep
            .iter()
            .filter(|id| !self.browse.rows.contains_key(id))
            .copied()
            .collect::<Vec<_>>();
        if needed.is_empty() {
            self.browse.rows.retain(|id, _| keep.contains(id));
            return false;
        }
        if !load_rows(self, &needed) {
            self.browse.error = Some(String::from("Could not load some cards"));
            return true;
        }
        self.browse.rows.retain(|id, _| keep.contains(id));
        true
    }

    fn ui_browse_data_pinned_rows(&self) -> Vec<Id> {
        let mut pinned = self
            .browse
            .selection
            .primary()
            .map_or_else(Vec::new, |id| vec![*id]);
        if let Some(id) = self.browse.menu.as_ref().map(|menu| menu.id) {
            pinned.push(id);
        }
        pinned
    }
}

fn entry_card_id(entry: &BrowseEntry, hits: &[BrowseHit]) -> Option<Id> {
    match entry {
        BrowseEntry::Card { row } => hits.get(*row).map(|hit| hit.card_id),
        BrowseEntry::Group(_) => None,
    }
}
