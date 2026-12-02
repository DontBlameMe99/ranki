//! Search results, table grouping, and plain-text card labels.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use ranki_model::{BrowseCard, Card, CardQueue, Id, Note, NoteModel};

use crate::{app::State as AppState, card_view, note_types, theme};

/// One search match, before its card and note are read.
#[derive(Clone, Debug)]
pub struct BrowseHit {
    pub card_id: Id,
    pub deck_path: String,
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
    let rows = &mut state.browse.rows;
    for (card, note) in loaded {
        if let Some(row) = browser_row(&card, &note, &deck_names, &models) {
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
        .selected
        .primary()
        .map_or_else(Vec::new, |id| vec![id]);
    if let Some(id) = state.browse.menu.as_ref().map(|menu| menu.id) {
        pinned.push(id);
    }
    pinned
}
/// Sorts by the note's sort field, then id, so the table order is stable.
pub(super) fn sort_browse_cards(cards: &mut [BrowseCard]) {
    cards.sort_by(|left, right| {
        left.sort_field
            .cmp(&right.sort_field)
            .then_with(|| left.card_id.cmp(&right.card_id))
    });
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
        preview: question.clone(),
        question,
        tags,
        due: due_label(card),
        model: note_types::label(model),
        ordinal: card.ordinal,
        occlusion: model.is_image_occlusion(),
        leech,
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

#[cfg(test)]
mod tests {
    use super::{BrowseEntry, BrowseHit, browser_row, build_browse_entries};
    use ranki_model::{
        Card, CardQueue, CardType, Id, Note, NoteKind, NoteModel,
    };
    use std::collections::{HashMap, HashSet};

    fn card(deck_id: Id, ordinal: u16) -> Card {
        Card {
            id: 1,
            note_id: 2,
            deck_id,
            ordinal,
            modified: 0,
            usn: 0,
            card_type: CardType::New,
            queue: CardQueue::New,
            due: 0,
            interval: 0,
            factor: 2500,
            reps: 0,
            lapses: 0,
            left: 0,
            original_due: 0,
            original_deck_id: 0,
            flags: 0,
            data: String::new(),
        }
    }

    fn note(model_id: Id, fields: Vec<String>, tags: Vec<String>) -> Note {
        Note {
            id: 2,
            guid: String::new(),
            model_id,
            modified: 0,
            usn: 0,
            tags,
            fields,
            sort_field: String::new(),
            checksum: 0,
            flags: 0,
            data: String::new(),
        }
    }

    #[test]
    fn browser_row_keeps_the_full_question_and_its_tags() {
        let model = NoteModel {
            id: 10,
            name: "Basic".into(),
            ..NoteModel::default()
        };
        let question = "long word ".repeat(30).trim_end().to_owned();
        let note = note(
            10,
            vec![question.clone()],
            vec![String::new(), "  ".into(), "spanish".into(), "later".into()],
        );
        let decks = HashMap::<Id, &str>::from([(7, "rbbk::spanish")]);
        let models = HashMap::<Id, &NoteModel>::from([(10, &model)]);
        let row =
            browser_row(&card(7, 0), &note, &decks, &models).expect("row");
        assert_eq!(row.preview, question);
        assert_eq!(row.question, question);
        assert_eq!(row.tags, ["spanish", "later"]);
        assert_eq!(row.deck, "rbbk::spanish");
        assert_eq!(row.model, "Basic");
    }

    #[test]
    fn browser_row_names_an_imported_duplicate_by_its_stock_type() {
        let model = NoteModel {
            id: 10,
            name: "Basic_".into(),
            ..NoteModel::default()
        };
        let decks = HashMap::<Id, &str>::new();
        let models = HashMap::<Id, &NoteModel>::from([(10, &model)]);
        let row = browser_row(
            &card(9, 0),
            &note(10, vec![String::from("Question?")], Vec::new()),
            &decks,
            &models,
        )
        .expect("row");
        assert_eq!(row.model, "Basic", "Anki's underscore rename is hidden");
    }

    #[test]
    fn browser_row_marks_leech_notes_from_their_tag() {
        let model = NoteModel {
            id: 10,
            name: "Basic".into(),
            ..NoteModel::default()
        };
        let decks = HashMap::<Id, &str>::new();
        let models = HashMap::<Id, &NoteModel>::from([(10, &model)]);
        let leeched = note(
            10,
            vec![String::from("Question?")],
            vec![String::from("spanish"), String::from("Leech")],
        );
        let row =
            browser_row(&card(9, 0), &leeched, &decks, &models).expect("row");
        assert!(row.leech, "the leech tag marks the row");
        assert_eq!(
            row.tags,
            ["spanish", "Leech"],
            "the tag row still lists every tag"
        );
        let plain = note(
            10,
            vec![String::from("Question?")],
            vec![String::from("leeching")],
        );
        let row =
            browser_row(&card(9, 0), &plain, &decks, &models).expect("row");
        assert!(!row.leech, "a longer tag is not the leech tag");
    }

    #[test]
    fn browser_row_keeps_cloze_and_image_fallbacks() {
        let cloze = NoteModel {
            id: 11,
            name: "Cloze".into(),
            kind: NoteKind::Cloze,
            ..NoteModel::default()
        };
        let models = HashMap::<Id, &NoteModel>::from([(11, &cloze)]);
        let decks = HashMap::<Id, &str>::new();
        let cloze_note =
            note(11, vec!["{{c1::Hola}} world".into()], Vec::new());
        let row = browser_row(&card(9, 0), &cloze_note, &decks, &models)
            .expect("row");
        assert_eq!(row.question, "[...] world");
        let image_note =
            note(11, vec![r#"<img src="flag.png">"#.into()], Vec::new());
        let row = browser_row(&card(9, 1), &image_note, &decks, &models)
            .expect("row");
        assert_eq!(row.question, "flag.png");
        assert_eq!(row.tags.len(), 0);
        assert_eq!(row.deck, "Deck 9");
    }

    #[test]
    fn browser_row_names_the_occlusion_image() {
        let model = ranki_model::StockModelKind::ImageOcclusion.definition();
        let models = HashMap::<Id, &NoteModel>::from([(model.id, &model)]);
        let decks = HashMap::<Id, &str>::new();
        let occlusion = note(
            0,
            vec![
                String::from(
                    "{{c1::image-occlusion:rect:left=0.1:top=0.2:width=0.3:height=0.4}}",
                ),
                String::from(r#"<img src="cat.png">"#),
            ],
            Vec::new(),
        );
        let row =
            browser_row(&card(9, 0), &occlusion, &decks, &models).expect("row");
        assert_eq!(row.question, "cat.png");
        assert!(row.occlusion, "the row is marked as occlusion");
        let mut blank = occlusion;
        if let Some(field) = blank.fields.get_mut(1) {
            field.clear();
        }
        let row =
            browser_row(&card(9, 0), &blank, &decks, &models).expect("row");
        assert_eq!(row.question, "Image", "a missing picture still names one");
    }

    #[test]
    fn groups_nest_expanded_decks() {
        let hits = vec![
            BrowseHit {
                card_id: 1,
                deck_path: "rbbk::spanish".into(),
            },
            BrowseHit {
                card_id: 2,
                deck_path: "rbbk::german".into(),
            },
            BrowseHit {
                card_id: 3,
                deck_path: "other".into(),
            },
        ];
        let expanded = HashSet::from([
            "rbbk".to_owned(),
            "rbbk::spanish".to_owned(),
            "rbbk::german".to_owned(),
        ]);
        let entries = build_browse_entries(&hits, &expanded);
        let rbbk = entries
            .iter()
            .find_map(|entry| match entry {
                BrowseEntry::Group(group) if group.path == "rbbk" => {
                    Some(group)
                }
                BrowseEntry::Group(_) | BrowseEntry::Card { .. } => None,
            })
            .expect("rbbk group");
        assert_eq!(rbbk.count, 2);
        assert!(rbbk.expanded);
        assert!(rbbk.has_children);
        assert!(
            entries.iter().any(|entry| matches!(
                entry,
                BrowseEntry::Group(group)
                    if group.path == "rbbk::spanish" && !group.has_children
            )),
            "spanish group"
        );
        assert_eq!(
            entries
                .iter()
                .filter(|entry| matches!(entry, BrowseEntry::Card { .. }))
                .count(),
            2
        );
    }
}
