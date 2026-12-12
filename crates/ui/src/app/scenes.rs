//! Scenes the headless tooling renders, and the fixtures they seed.

use ranki_core::CardMemory;
use ranki_model::{
    Card, CardQueue, CardTemplate, CardType, Deck, DeckStats, Note, NoteKind,
    NoteModel, StockModelKind, TagUsage,
};
use rune::TextEdit;
use std::sync::Arc;

use super::{Confirmation, State, ToastKind, View, note_collection_change};
use crate::{
    ThemeChoice, add_card, browse,
    card_view::{self, Side},
    deck_options, decks, exam, filtered_deck, note_types,
    review::Phase,
    statistics, study_ahead, sync,
};

type Scene = (&'static str, fn(&mut State));

/// Scenes the headless tooling renders: `--scene decks`, `--scene answer`, ... .
pub const SCENES: &[Scene] = &[
    ("decks", scene_decks),
    ("browse", scene_browse),
    ("question", scene_question),
    ("answer", scene_answer),
    ("typing", scene_typing),
    ("typing-answer", scene_typing_answer),
    ("question-rich", scene_question_rich),
    ("answer-rich", scene_answer_rich),
    ("add", scene_add),
    ("add-occlusion", scene_add_occlusion),
    ("edit-occlusion", scene_edit_occlusion),
    ("add-long", scene_add_long),
    ("add-typst", scene_add_typst),
    ("add-typst-error", scene_add_typst_error),
    ("statistics", scene_statistics),
    ("statistics-all", scene_statistics_all),
    ("settings", scene_settings),
    ("settings-amoled", scene_settings_amoled),
    ("help", scene_help),
    ("help-editing", scene_help_editing),
    ("help-typing", scene_help_typing),
    ("deck-options", scene_deck_options),
    ("filtered-deck", scene_filtered_deck),
    ("study-ahead", scene_study_ahead),
    ("caught-up", scene_caught_up),
    ("import-csv", scene_import_csv),
    ("export-deck", scene_export),
    ("import-deck", scene_import),
    ("exam-chip", scene_exam_chip),
    ("exam-dialog", scene_exam_dialog),
    ("exam-dialog-infeasible", scene_exam_dialog_infeasible),
    ("exam-consolidate", scene_exam_consolidate),
    ("note-types", scene_note_types),
    ("note-types-selected", scene_note_types_selected),
    ("tags", scene_tags),
    ("tags-selected", scene_tags_selected),
    ("tags-many", scene_tags_many),
    ("tags-confirm", scene_tags_confirm),
    ("toast", scene_toast),
    ("confirm", scene_confirm),
    ("sync-running", scene_sync_running),
    ("sync-conflict", scene_sync_conflict),
    ("sync-conflict-review", scene_sync_conflict_review),
    ("sync-conflict-edit", scene_sync_conflict_edit),
];

fn scene_decks(state: &mut State) {
    state.view = View::Decks;

    let stat = |counts: [usize; 4]| DeckStats {
        new_cards: counts[0],
        learning_cards: counts[1],
        review_cards: counts[2],
        total_cards: counts[3],
    };
    let fixture = [
        (1, "WorldFlags", stat([0, 0, 14, 204])),
        (2, "personal", stat([0, 0, 0, 2])),
        (3, "rbbk", stat([0, 0, 1, 166])),
        (4, "rbbk::databases", stat([0, 0, 0, 20])),
        (5, "rbbk::electrical_engineering", stat([0, 0, 1, 24])),
        (6, "rbbk::german", stat([0, 0, 0, 22])),
        (7, "rbbk::mathematics", stat([0, 0, 0, 25])),
        (
            8,
            "rbbk::operating_systems_and_networking",
            stat([0, 0, 0, 21]),
        ),
        (9, "rbbk::software_engineering", stat([0, 0, 0, 26])),
        (10, "rbbk::spanish", stat([0, 0, 0, 28])),
    ];
    state.decks = fixture
        .iter()
        .map(|(id, name, _)| Deck {
            id: *id,
            name: (*name).to_owned(),
            description: String::new(),
        })
        .collect();
    state.decks_ui.stats = fixture.iter().map(|(_, _, stats)| *stats).collect();
    state.decks_ui.totals = stat([0, 0, 15, 372]);
    state.decks_ui.forecast = vec![15, 12, 9, 9, 6, 7, 7];
    state.decks_ui.forecast_done_today = 6;
    // Sunday 29 Dec 2024, so the forecast week starts on Sunday.
    state.decks_ui.collection_start = 20_086 * 86_400;
    state.decks_ui.today = 0;
    state.decks_ui.stale = false;
    state.expanded.insert(String::from("rbbk"));
    state.selected = None;
}

fn scene_browse(state: &mut State) {
    state.view = View::Browse;
    browse::refresh(state);
}

const fn scene_question(state: &mut State) {
    state.view = View::Review;
    state.review.scope_all = true;
    state.pending_scene = Some(false);
}

const fn scene_answer(state: &mut State) {
    state.view = View::Review;
    state.review.scope_all = true;
    state.pending_scene = Some(true);
}

/// A type-in-the-answer card on the stage, half answered.
fn scene_typing(state: &mut State) {
    scene_typing_card(state, false);
}

/// The same card revealed, with the typed answer compared to the expected one.
fn scene_typing_answer(state: &mut State) {
    scene_typing_card(state, true);
}

/// Seeds a typing card on the stage without leaning on the collection, so the
/// headless render shows the answer box whatever the fixture holds.
fn scene_typing_card(state: &mut State, reveal: bool) {
    let model = StockModelKind::BasicTyping.definition();
    let note = Note {
        id: 1,
        guid: String::new(),
        model_id: model.id,
        modified: 0,
        usn: 0,
        tags: Vec::new(),
        fields: vec![String::from("Capital of France?"), String::from("Paris")],
        sort_field: String::from("Capital of France?"),
        checksum: 0,
        flags: 0,
        data: String::new(),
    };
    let card = Card {
        id: 1,
        note_id: 1,
        deck_id: 1,
        ordinal: 0,
        modified: 0,
        usn: 0,
        card_type: CardType::New,
        queue: CardQueue::New,
        due: 0,
        interval: 0,
        factor: 0,
        reps: 0,
        lapses: 0,
        left: 0,
        original_due: 0,
        original_deck_id: 0,
        flags: 0,
        data: String::new(),
    };
    state.view = View::Review;
    state.review.scope_all = true;
    select_first_deck(state);
    state.review.question =
        Some(card_view::build(&model, &note, 0, Side::Question));
    state.review.answer =
        Some(card_view::build(&model, &note, 0, Side::Answer));
    state.review.note = Some(note);
    state.review.current = Some(card);
    state.review.typed = TextEdit::new("Pariss");
    state.review.typed.focused = !reveal;
    state.review.session_weight = 2;
    let _ = state.review.weights.insert(1, 2);
    state.review.previews = [-60, -600, 1, 4];
    state.review.phase = if reveal {
        Phase::Answer
    } else {
        Phase::Question
    };
}

fn scene_question_rich(state: &mut State) {
    scene_rich_card(state, false);
}

fn scene_answer_rich(state: &mut State) {
    scene_rich_card(state, true);
}

/// A fabricated cloze card with note type CSS, inline formatting, a hidden
/// helper block, and media tags, for the headless rich rendering checks.
fn scene_rich_card(state: &mut State, reveal: bool) {
    let model = NoteModel {
        id: 1,
        name: String::from("Rich Cloze"),
        fields: vec![String::from("Text"), String::from("Back Extra")],
        templates: vec![CardTemplate {
            name: String::from("Cloze"),
            question_format: String::from("{{cloze:Text}}"),
            answer_format: String::from("{{cloze:Text}}<br>\n{{Back Extra}}"),
            ord: 0,
        }],
        css: String::from(
            ".card {\n    font-size: 26px;\n    text-align: left;\n    color: #ffcc00;\n}\n.cloze {\n    color: #00ff88;\n}\n.nightMode .cloze {\n    color: #88ccff;\n}\n.nightMode .card {\n    color: #ffcc00;\n}\n",
        ),
        sort_field_index: 0,
        kind: NoteKind::Cloze,
        original_stock_kind: Some(5),
        field_tags: vec![Some(0), Some(1)],
        template_ordinals: vec![0],
        raw_config: None,
        raw_json: None,
    };
    let note = Note {
        id: 1,
        guid: String::new(),
        model_id: model.id,
        modified: 0,
        usn: 0,
        tags: Vec::new(),
        fields: vec![
            String::from(
                "The {{c1::hidden word}} has <b>bold</b> <i>italic</i> <u>under</u> <s>struck</s> r&#233;sum&#233;.<div style=\"display: none\">hidden helper</div><video src=\"clip.mp4\"></video><audio src=\"tone.mp3\"></audio><img src=\"pic.png\">",
            ),
            String::from(
                "Back <b>bold</b> text [sound:back.mp3]<button>Toggle masks</button>",
            ),
        ],
        sort_field: String::new(),
        checksum: 0,
        flags: 0,
        data: String::new(),
    };
    let card = Card {
        id: 1,
        note_id: 1,
        deck_id: 1,
        ordinal: 0,
        modified: 0,
        usn: 0,
        card_type: CardType::New,
        queue: CardQueue::New,
        due: 0,
        interval: 0,
        factor: 0,
        reps: 0,
        lapses: 0,
        left: 0,
        original_due: 0,
        original_deck_id: 0,
        flags: 0,
        data: String::new(),
    };
    state.view = View::Review;
    state.review.scope_all = true;
    select_first_deck(state);
    state.review.question =
        Some(card_view::build(&model, &note, 0, Side::Question));
    state.review.answer =
        Some(card_view::build(&model, &note, 0, Side::Answer));
    state.review.note = Some(note);
    state.review.current = Some(card);
    state.review.session_weight = 2;
    let _ = state.review.weights.insert(1, 2);
    state.review.previews = [-60, -600, 1, 4];
    state.review.phase = if reveal {
        Phase::Answer
    } else {
        Phase::Question
    };
}

fn scene_add(state: &mut State) {
    state.view = View::AddCard;
    select_first_deck(state);
    add_card::refresh(state);
    add_card::seed_cloze_scene(state);
}

fn scene_add_long(state: &mut State) {
    state.view = View::AddCard;
    select_first_deck(state);
    add_card::refresh(state);
    add_card::seed_long_edit_scene(state);
}

fn scene_add_typst(state: &mut State) {
    state.view = View::AddCard;
    select_first_deck(state);
    add_card::refresh(state);
    state.options.math_syntax = ranki_model::MathSyntax::Typst;
    add_card::seed_typst_scene(state);
}

fn scene_add_typst_error(state: &mut State) {
    state.view = View::AddCard;
    select_first_deck(state);
    add_card::refresh(state);
    state.options.math_syntax = ranki_model::MathSyntax::Typst;
    add_card::seed_typst_error_scene(state);
}

fn scene_add_occlusion(state: &mut State) {
    state.view = View::AddCard;
    select_first_deck(state);
    add_card::refresh(state);
    add_card::seed_occlusion_scene(state);
}
/// Opens a stored image-occlusion note in the form, masks and all.
fn scene_edit_occlusion(state: &mut State) {
    let Some((card_id, note_id)) = state
        .store
        .browse_cards("")
        .ok()
        .into_iter()
        .flatten()
        .find_map(|entry| {
            let card = state.store.card(entry.card_id).ok().flatten()?;
            let note = state.store.note(card.note_id).ok().flatten()?;
            let model = state
                .models
                .iter()
                .find(|model| model.id == note.model_id)?;
            model.is_image_occlusion().then_some((card.id, note.id))
        })
    else {
        return;
    };
    add_card::seed_edit_occlusion_scene(state, card_id, note_id);
}

fn scene_statistics(state: &mut State) {
    state.view = View::Statistics;
    statistics::seed_scene(state);
}

fn scene_statistics_all(state: &mut State) {
    scene_statistics(state);
    state.statistics.range = statistics::Range::All;
}

fn scene_settings(state: &mut State) {
    state.view = View::Settings;
    state.options.theme = ThemeChoice::System;
    state.options.reduce_motion = None;
    state.options.math_syntax = ranki_model::MathSyntax::Latex;
    state.options.amoled = false;
    let _ = state.store.set_rollover(0);
    state.settings.rollover = 0;
    sync::seed_signed_in_for_scene(state);
}

fn scene_settings_amoled(state: &mut State) {
    scene_settings(state);
    // The scene promises a black page whatever the harness reports as the
    // desktop's appearance.
    state.options.theme = ThemeChoice::Dark;
    state.options.amoled = true;
}

const fn scene_help(state: &mut State) {
    state.help_open = true;
}

fn scene_help_editing(state: &mut State) {
    state.help_open = true;
    state.options.shortcuts.insert("again", "q");
    state.options.shortcuts.insert("suspend", "");
    state.nav.help_capture = Some(super::keymap::Capture {
        action: super::keymap::Action::Hard,
        refusal: Some(super::keymap::Refusal::Held {
            sequence: String::from("q"),
            holder: super::keymap::Action::Again,
        }),
        typed: false,
    });
}

fn scene_help_typing(state: &mut State) {
    state.help_open = true;
    state.options.shortcuts.insert("again", "q");
    state.nav.help_draft = rune::TextEdit::new(String::from("q"));
    state.nav.help_capture = Some(super::keymap::Capture {
        action: super::keymap::Action::Hard,
        refusal: Some(super::keymap::Refusal::Held {
            sequence: String::from("q"),
            holder: super::keymap::Action::Again,
        }),
        typed: true,
    });
}

fn scene_deck_options(state: &mut State) {
    state.view = View::Decks;
    select_first_deck(state);
    decks::refresh(state);
    if let Some(deck) = state.selected {
        deck_options::open(state, deck);
    }
    state.deck_options.memory = estimate_fixture();
}

/// A deck of 240 studied cards, so the estimate chart has a real spread.
fn estimate_fixture() -> Vec<CardMemory> {
    (0..240_usize)
        .map(|index| {
            let step = f32::from(u16::try_from(index % 40).unwrap_or(0));
            CardMemory {
                stability: 1.5 * 1.16_f32.powf(step),
                difficulty: 2.0
                    + f32::from(u16::try_from(index % 9).unwrap_or(0)),
                elapsed_days: if index % 37 == 0 {
                    30
                } else {
                    u32::try_from(index % 4).unwrap_or(0)
                },
            }
        })
        .collect()
}

/// A filtered deck form in preview mode, so the delay fields show too.
fn scene_filtered_deck(state: &mut State) {
    state.view = View::Decks;
    select_first_deck(state);
    decks::refresh(state);
    filtered_deck::open_create(state);
    state.filtered_deck.search = rune::TextEdit::new("tag:exam is:due");
    state.filtered_deck.reschedule = false;
    state.filtered_deck.second_search = rune::TextEdit::new("is:new");
}

/// A finished session whose deck still has cards coming, so the caught-up
/// panel draws its study ahead offer.
fn scene_caught_up(state: &mut State) {
    state.view = View::Review;
    let deck = state.decks.first().map(|deck| deck.id);
    state.selected = deck;
    state.review.scope_all = false;
    state.review.study_ahead = deck;
}

fn scene_study_ahead(state: &mut State) {
    state.view = View::Decks;
    decks::refresh(state);
    let deck = state
        .decks
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            state
                .decks_ui
                .stats
                .get(*index)
                .is_some_and(|stats| stats.total_cards > 0)
        })
        .max_by_key(|(_, deck)| deck.name.matches("::").count())
        .map(|(_, deck)| deck.id)
        .or_else(|| state.decks.first().map(|deck| deck.id));
    if let Some(deck_id) = deck {
        study_ahead::seed_scene(
            state,
            deck_id,
            vec![0, 4, 6, 3, 4, 0, 0, 0],
            17,
        );
    }
}

fn scene_import_csv(state: &mut State) {
    scene_decks(state);
    decks::seed_csv_import(state);
}

fn scene_import(state: &mut State) {
    scene_decks(state);
    decks::seed_import(state);
}

fn scene_export(state: &mut State) {
    scene_decks(state);
    decks::seed_export(state);
}

/// The deck the exam scenes plan for: the seeded parent when it exists.
fn exam_deck(state: &State) -> Option<ranki_model::Id> {
    state
        .decks
        .iter()
        .find(|deck| deck.name == "rbbk")
        .or_else(|| state.decks.iter().find(|deck| deck.name != "Default"))
        .or_else(|| state.decks.first())
        .map(|deck| deck.id)
}

fn expand_all(state: &mut State) {
    let prefixes: Vec<String> = state
        .decks
        .iter()
        .flat_map(|deck| {
            deck.name.match_indices("::").filter_map(|(index, _)| {
                deck.name.get(..index).map(str::to_owned)
            })
        })
        .collect();
    for prefix in prefixes {
        let _ = state.expanded.insert(prefix);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a scene seeds one plan: its deck, date, buffer and cap"
)]
fn plan_exam(
    state: &mut State,
    days: i64,
    buffer: u8,
    cap: u32,
) -> Option<ranki_model::Id> {
    let deck = exam_deck(state)?;
    let today = exam::local_day(exam::now_secs());
    let plan = ranki_model::ExamPlan {
        deck,
        date: today.saturating_add(days),
        buffer_days: buffer,
        review_cap: cap,
        created_at: exam::now_secs(),
    };
    let _ = state.store.write_exam_plan(&plan);
    note_collection_change(state);
    Some(deck)
}

fn scene_exam_chip(state: &mut State) {
    state.view = View::Decks;
    let _ = plan_exam(state, 24, 3, 200);
    expand_all(state);
    decks::refresh(state);
}

fn scene_exam_dialog(state: &mut State) {
    scene_exam_chip(state);
    if let Some(deck) = exam_deck(state) {
        exam::open(state, deck);
    }
}

fn scene_exam_dialog_infeasible(state: &mut State) {
    state.view = View::Decks;
    let _ = plan_exam(state, 1, 0, 1);
    expand_all(state);
    decks::refresh(state);
    if let Some(deck) = exam_deck(state) {
        exam::open(state, deck);
    }
}

fn scene_exam_consolidate(state: &mut State) {
    state.view = View::Decks;
    let _ = plan_exam(state, 2, 3, 200);
    expand_all(state);
    decks::refresh(state);
}

fn scene_note_types(state: &mut State) {
    state.view = View::NoteTypes;
    note_types::refresh(state);
}

/// The type list with three types picked and their menu open. The range grows
/// from the type the editor already shows, as a Shift-click would, and the
/// press that opens the menu lands on the last row of it.
fn scene_note_types_selected(state: &mut State) {
    scene_note_types(state);
    let order = state
        .models
        .iter()
        .map(|model| model.id)
        .collect::<Vec<_>>();
    if let Some(id) = order.get(2) {
        let shift = rune::Mods {
            shift: true,
            ..rune::Mods::default()
        };
        state.note_types.selection.click(*id, &order, shift);
        note_types::open_menu(
            state,
            *id,
            rune::PointerPress { x: 300.0, y: 290.0 },
        );
    }
}

/// The tag list with real counts, including one name long enough to truncate
/// inside its row on a phone.
fn scene_tags(state: &mut State) {
    state.view = View::Tags;
    state.tags.tags = [
        ("biology::cells", 12_usize),
        ("exam", 3),
        ("language::verbs", 1),
        ("leech", 0),
        ("medical_terminology_of_the_second_year_programme", 0),
    ]
    .into_iter()
    .map(|(name, notes)| TagUsage {
        name: name.to_owned(),
        notes,
    })
    .collect();
    state.tags.changed();
}

/// The tag list with two tags picked and their menu open: a Ctrl-click starts
/// the pick, a Shift-click takes the row beside it, and the press that opens
/// the menu lands on the row the range ended on.
fn scene_tags_selected(state: &mut State) {
    scene_tags(state);
    let order = state.tags.visible_names();
    let ctrl = rune::Mods {
        ctrl: true,
        ..rune::Mods::default()
    };
    if let Some(name) = order.get(1) {
        state.tags.selection.click(name.clone(), &order, ctrl);
    }
    let shift = rune::Mods {
        shift: true,
        ..rune::Mods::default()
    };
    if let Some(name) = order.get(2) {
        state.tags.selection.click(name.clone(), &order, shift);
        state.tags.menu = Some(rune::PointerPress { x: 300.0, y: 320.0 });
    }
}

/// The tag list a collection of thousands fills: the screen draws the rows in
/// its window and no more, so this renders and scrolls like the five-tag one.
fn scene_tags_many(state: &mut State) {
    state.view = View::Tags;
    state.tags.tags = (0..5_000)
        .map(|index| TagUsage {
            name: format!("topic_{:02}::tag_{index:04}", index % 37),
            notes: index % 13,
        })
        .collect();
    state.tags.changed();
}

/// The tag list behind the removal confirmation of a name with no spaces in it.
fn scene_tags_confirm(state: &mut State) {
    scene_tags(state);
    state.confirmation = Some(Confirmation::RemoveTag {
        names: vec![String::from(
            "uni_ai_concept_01ed5a8e90387263752fb53fea6696af244295d8f6f7082a39616d4272cc05a8",
        )],
        notes: 0,
        children: 0,
    });
}

fn scene_toast(state: &mut State) {
    state.toast(ToastKind::Success, "Card added to Visual Deck");
    state.toast(ToastKind::Warning, "3 media files are missing");
    state.toast(
        ToastKind::Error,
        "AnkiWeb sync failed: check your connection",
    );
}

fn scene_confirm(state: &mut State) {
    state.confirmation = Some(Confirmation::RemoveUnusedTags { tags: 2 });
}

fn scene_sync_running(state: &mut State) {
    scene_decks(state);
    sync::seed_running_for_scene(state);
}

/// A signed-in window waiting on a sync conflict, with runners that answer
/// the choice without reaching the network.
fn seed_sync_conflict(state: &mut State) {
    sync::seed_signed_in_for_scene(state);
    state.sync.conflict = Some(String::from(
        "both collections changed their deck or note type structure since the last sync",
    ));
    state.sync.conflict_run = Arc::new(|_, _, _, _, _, keep_local, _| {
        Ok(ranki_sync::SyncedCollection {
            outcome: if keep_local {
                ranki_sync::SyncOutcome::Uploaded
            } else {
                ranki_sync::SyncOutcome::Downloaded
            },
            media_usn: 0,
            staged: None,
        })
    });
    state.sync.media_run = Arc::new(|_, _, _, _, _, _, _, _| Ok(()));
}

fn scene_sync_conflict(state: &mut State) {
    scene_decks(state);
    seed_sync_conflict(state);
}

fn scene_sync_conflict_review(state: &mut State) {
    scene_question(state);
    seed_sync_conflict(state);
}

fn scene_sync_conflict_edit(state: &mut State) {
    scene_add(state);
    seed_sync_conflict(state);
}
fn select_first_deck(state: &mut State) {
    if state.selected.is_none() {
        state.selected = state.decks.first().map(|deck| deck.id);
    }
}
