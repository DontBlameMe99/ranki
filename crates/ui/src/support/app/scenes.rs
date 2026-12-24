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
    ("toast-long", scene_toast_long),
    ("confirm", scene_confirm),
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
    state.decks_ui.collection_start = 20_086 * 86_400;
    state.decks_ui.today = 0;
    state.decks_ui.mark_fresh();
    state.expanded.insert(String::from("rbbk"));
    state.selected = None;
}

fn scene_browse(state: &mut State) {
    state.view = View::Browse;
    browse::refresh(state);
}

const fn scene_question(state: &mut State) {
    state.view = View::Review;
    state.review.set_scope_all(true);
    state.pending_scene = Some(false);
}

const fn scene_answer(state: &mut State) {
    state.view = View::Review;
    state.review.set_scope_all(true);
    state.pending_scene = Some(true);
}

fn scene_typing(state: &mut State) {
    scene_typing_card(state, false);
}

fn scene_typing_answer(state: &mut State) {
    scene_typing_card(state, true);
}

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
    state.review.set_scope_all(true);
    select_first_deck(state);
    state.review.question = Some(
        card_view::CardView::new(&model, &note)
            .page(0, Side::Question)
            .build(),
    );
    state.review.answer = Some(
        card_view::CardView::new(&model, &note)
            .page(0, Side::Answer)
            .build(),
    );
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

fn rich_cloze_model() -> NoteModel {
    NoteModel {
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
    }
}

fn scene_rich_card(state: &mut State, reveal: bool) {
    let model = rich_cloze_model();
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
    state.review.set_scope_all(true);
    select_first_deck(state);
    state.review.question = Some(
        card_view::CardView::new(&model, &note)
            .page(0, Side::Question)
            .build(),
    );
    state.review.answer = Some(
        card_view::CardView::new(&model, &note)
            .page(0, Side::Answer)
            .build(),
    );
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
    state.options.theme = ThemeChoice::Dark;
    state.options.amoled = true;
}

const fn scene_help(state: &mut State) {
    state.set_help_open(true);
}

fn scene_help_editing(state: &mut State) {
    state.set_help_open(true);
    state.options.shortcuts.insert("again", "q");
    state.options.shortcuts.insert("suspend", "");
    state.nav.help.capture = Some(super::keymap::Capture {
        action: super::keymap::Action::Hard,
        refusal: Some(super::keymap::Refusal::Held {
            sequence: String::from("q"),
            holder: super::keymap::Action::Again,
        }),
        typed: false,
    });
}

fn scene_help_typing(state: &mut State) {
    state.set_help_open(true);
    state.options.shortcuts.insert("again", "q");
    state.nav.help.draft = rune::TextEdit::new(String::from("q"));
    state.nav.help.capture = Some(super::keymap::Capture {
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

fn scene_filtered_deck(state: &mut State) {
    state.view = View::Decks;
    select_first_deck(state);
    decks::refresh(state);
    filtered_deck::open_create(state);
    state.filtered_deck.search = rune::TextEdit::new("tag:exam is:due");
    state.filtered_deck.reschedule = false;
    state.filtered_deck.second_search = rune::TextEdit::new("is:new");
}

fn scene_caught_up(state: &mut State) {
    state.view = View::Review;
    let deck = state.decks.first().map(|deck| deck.id);
    state.selected = deck;
    state.review.set_scope_all(false);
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
            study_ahead::SceneSeed {
                deck: deck_id,
                per_day: vec![0, 4, 6, 3, 4, 0, 0, 0],
                matched: 17,
            },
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

impl State {
    fn record_exam_plan(&mut self, plan: ranki_model::ExamPlan) {
        let _ = self.store.write_exam_plan(&plan);
        note_collection_change(self);
    }
}

fn scene_exam_chip(state: &mut State) {
    state.view = View::Decks;
    if let Some(deck) = exam_deck(state) {
        let today = exam::local_day(super::now_secs());
        state.record_exam_plan(ranki_model::ExamPlan {
            deck,
            date: today.saturating_add(24),
            created_at: super::now_secs(),
            ..ranki_model::ExamPlan::default()
        });
    }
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
    if let Some(deck) = exam_deck(state) {
        let today = exam::local_day(super::now_secs());
        state.record_exam_plan(ranki_model::ExamPlan {
            deck,
            date: today.saturating_add(1),
            buffer_days: 0,
            review_cap: 1,
            created_at: super::now_secs(),
        });
    }
    expand_all(state);
    decks::refresh(state);
    if let Some(deck) = exam_deck(state) {
        exam::open(state, deck);
    }
}

fn scene_exam_consolidate(state: &mut State) {
    state.view = View::Decks;
    if let Some(deck) = exam_deck(state) {
        let today = exam::local_day(super::now_secs());
        state.record_exam_plan(ranki_model::ExamPlan {
            deck,
            date: today.saturating_add(2),
            created_at: super::now_secs(),
            ..ranki_model::ExamPlan::default()
        });
    }
    expand_all(state);
    decks::refresh(state);
}

fn scene_note_types(state: &mut State) {
    state.view = View::NoteTypes;
    note_types::refresh(state);
}

fn scene_note_types_selected(state: &mut State) {
    scene_note_types(state);
    let order = state
        .models
        .iter()
        .map(|model| model.id)
        .collect::<Vec<_>>();
    if let Some(id) = order.get(2) {
        state.note_types.selection.extend(*id, &order);
        note_types::open_menu(
            state,
            *id,
            rune::PointerPress { x: 300.0, y: 290.0 },
        );
    }
}

fn scene_tags(state: &mut State) {
    state.view = View::Tags;
    state.tags.set_tags(
        [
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
        .collect(),
    );
}

fn scene_tags_selected(state: &mut State) {
    scene_tags(state);
    let order = state.tags.visible_names();
    if let Some(name) = order.get(1) {
        state.tags.toggle_tag(name.clone());
    }
    if let Some(name) = order.get(2) {
        state.tags.extend_tag(name.clone());
        state
            .tags
            .open_menu_for(name, rune::PointerPress { x: 300.0, y: 320.0 });
    }
}

fn scene_tags_many(state: &mut State) {
    state.view = View::Tags;
    state.tags.set_tags(
        (0..5_000)
            .map(|index| TagUsage {
                name: format!("topic_{:02}::tag_{index:04}", index % 37),
                notes: index % 13,
            })
            .collect(),
    );
}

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

fn scene_toast_long(state: &mut State) {
    state.toast(
        ToastKind::Error,
        "Sync failed: server message: Syncing failed, because your email address needs to be (re)confirmed. Please visit ankiweb.net, and log in as 2f6b9c1e-7a30-4d8e-9f64-1c2d3e4f5a6b@example.com to proceed.",
    );
}

fn scene_confirm(state: &mut State) {
    state.confirmation = Some(Confirmation::RemoveUnusedTags { tags: 2 });
}

fn seed_sync_conflict(state: &mut State) {
    sync::seed_signed_in_for_scene(state);
    state.sync.conflict = Some(String::from(
        "both collections changed their deck or note type structure since the last sync",
    ));
    state.sync.conflict_run = Arc::new(|_, keep_local| {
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
    state.sync.media_run = Arc::new(|_, _, _| Ok(()));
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
