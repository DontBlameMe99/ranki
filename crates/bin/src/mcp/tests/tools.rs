//! Tool handlers driven end to end through the server.

use ranki_model::Id;
use ranki_model::MathSyntax;
use ranki_model::Store;
use rmcp::handler::server::wrapper::Parameters;
use serde_json::json;

use super::add_card;
use super::add_input;
use super::answer_input;
use super::assert_not_found;
use super::due_input;
use super::find_input;
use super::mcp_server;
use super::mcp_server_with_syntax;
use super::ok;
use crate::error::ErrorCode;
use crate::mcp::RankiMcp;
use crate::mcp::error::ToolError;
use crate::mcp::inputs::AddNoteInput;
use crate::mcp::inputs::AnswerCardInput;
use crate::mcp::inputs::CreateDeckInput;
use crate::mcp::inputs::DueCardsInput;
use crate::mcp::inputs::DuplicateScopeInput;
use crate::mcp::inputs::FindCardsInput;
use crate::mcp::inputs::GetCardInput;
use crate::mcp::inputs::GetCardsInput;
use crate::mcp::inputs::GetDeckConfigInput;
use crate::mcp::inputs::GetNoteInput;
use crate::mcp::inputs::GetRolloverInput;
use crate::mcp::inputs::ListDecksInput;
use crate::mcp::inputs::RemoveDeckInput;
use crate::mcp::inputs::RenameDeckInput;
use crate::mcp::inputs::SetDeckConfigInput;
use crate::mcp::inputs::SetRolloverInput;
use crate::mcp::inputs::StatsInput;
use crate::mcp::inputs::UpdateNoteInput;

#[test]
fn deck_tools_create_rename_and_remove() {
    let (_directory, server) = mcp_server();
    let created = ok(server.create_deck(Parameters(CreateDeckInput {
        name: String::from("Study::Languages"),
        confirm: true,
    })));
    assert_eq!(created.name, "Study::Languages");

    let renamed = ok(server.rename_deck(Parameters(RenameDeckInput {
        id: created.id,
        name: String::from("Learning"),
        confirm: true,
    })));
    assert_eq!(renamed.id, created.id);
    assert_eq!(renamed.name, "Learning");

    let rejected = server
        .remove_deck(Parameters(RemoveDeckInput {
            id: created.id,
            confirm: false,
        }))
        .err()
        .unwrap_or_else(|| panic!("unconfirmed removal must fail"));
    let ToolError::Call(error) = rejected else {
        panic!("unconfirmed removal must be a tool error");
    };
    assert_eq!(error.code(), ErrorCode::Message);

    let removed = ok(server.remove_deck(Parameters(RemoveDeckInput {
        id: created.id,
        confirm: true,
    })));
    assert_eq!(removed.id, created.id);
    let decks = ok(server.list_decks(Parameters(ListDecksInput {}))).decks;
    assert!(!decks.iter().any(|deck| deck.id == created.id));
}

#[expect(clippy::too_many_lines, reason = "one end-to-end MCP note workflow")]
#[test]
fn note_tools_create_read_update_answer_and_report_cards() {
    let (_directory, server) = mcp_server();
    let deck = ok(server.create_deck(Parameters(CreateDeckInput {
        name: String::from("Study"),
        confirm: true,
    })));
    let mut input = add_input("Front");
    input.deck_id = None;
    input.deck_name = Some(String::from("study"));
    input.model_id = None;
    input.model_name = Some(String::from("Basic"));
    let added = ok(server.add_note(Parameters(input)));
    assert_eq!(added.card_ids.len(), 1);
    let card_id = added.card_ids[0];

    let found = ok(server.find_cards(Parameters(find_input("Front"))));
    assert_eq!(found.card_ids, vec![card_id]);
    assert!(!found.has_more);
    assert_eq!(found.next_offset, None);

    let due = ok(server.due_cards(Parameters(due_input())));
    assert_eq!(due.now_secs, 1_000_000);
    assert_eq!(due.cards[0].card.id, card_id);
    assert_eq!(
        due.cards[0].note.as_ref().unwrap().fields,
        vec!["Front", "Back"]
    );

    let without_notes = ok(server.due_cards(Parameters(DueCardsInput {
        include_notes: false,
        ..due_input()
    })));
    assert!(without_notes.cards[0].note.is_none());

    let read = ok(server.get_card(Parameters(GetCardInput { id: card_id })));
    let note_id = read.note.unwrap().id;
    assert_eq!(read.card.unwrap().id, card_id);

    let note = ok(server.get_note(Parameters(GetNoteInput { id: note_id })));
    assert_eq!(note.fields, vec!["Front", "Back"]);

    let updated = ok(server.update_note(Parameters(UpdateNoteInput {
        id: note_id,
        expected_modified: Some(note.modified),
        fields: Some(vec![String::from("Edited"), String::from("Back")]),
        tags: Some(vec![String::from("edited")]),
        model_id: None,
        model_name: None,
        deck_id: None,
        deck_name: None,
        confirm: true,
    })));
    assert_eq!(updated.id, note_id);
    assert_eq!(updated.fields, vec!["Edited", "Back"]);
    assert_eq!(updated.tags, vec!["edited"]);

    let stale = server
        .update_note(Parameters(UpdateNoteInput {
            id: note_id,
            expected_modified: Some(note.modified.saturating_sub(1)),
            fields: None,
            tags: None,
            model_id: None,
            model_name: None,
            deck_id: None,
            deck_name: None,
            confirm: true,
        }))
        .err()
        .unwrap();
    let ToolError::Call(error) = stale else {
        panic!("stale edits must be tool errors");
    };
    assert_eq!(error.to_string(), "note changed; read it again");

    let batch = ok(server.get_cards(Parameters(GetCardsInput {
        card_ids: vec![card_id, 999],
    })));
    assert_eq!(batch.cards.len(), 2);
    assert!(batch.cards[0].card.is_some());
    assert!(batch.cards[1].card.is_none());

    let reviewed = ok(server.answer_card(Parameters(answer_input(card_id))));
    assert_eq!(reviewed.card.id, card_id);
    assert_eq!(
        serde_json::to_value(reviewed.revlog.ease).unwrap(),
        json!(3)
    );
    assert_eq!(reviewed.revlog.time_ms, 1234);

    let stats = ok(server.stats(Parameters(StatsInput {
        deck_id: Some(deck.id),
        now_secs: Some(1_000_000),
    })));
    assert_eq!(stats.stats.total_cards, 1);
    assert_eq!(stats.stats.new_cards, 0);
}

#[test]
fn duplicate_options_are_exposed() {
    let (_directory, server) = mcp_server();
    assert!(server.add_note(Parameters(add_input("Dup"))).is_ok());
    assert!(server.add_note(Parameters(add_input("Dup"))).is_err());
    let mut allowed = add_input("Dup");
    allowed.allow_duplicate = Some(true);
    assert!(server.add_note(Parameters(allowed)).is_ok());
    let mut scoped = add_input("Scoped");
    scoped.duplicate_scope = Some(DuplicateScopeInput::Deck);
    scoped.check_children = Some(true);
    scoped.check_all_models = Some(true);
    assert!(server.add_note(Parameters(scoped)).is_ok());
}

#[test]
fn paginated_results_report_continuation() {
    let (_directory, server) = mcp_server();
    add_card(&server, "Page one");
    add_card(&server, "Page two");
    add_card(&server, "Page three");

    let first = ok(server.find_cards(Parameters(FindCardsInput {
        limit: 2,
        ..find_input("Page")
    })));
    assert_eq!(first.card_ids.len(), 2);
    assert!(first.has_more);
    assert_eq!(first.next_offset, Some(2));

    let second = ok(server.find_cards(Parameters(FindCardsInput {
        offset: 2,
        ..find_input("Page")
    })));
    assert_eq!(second.card_ids.len(), 1);
    assert!(!second.has_more);
    assert_eq!(second.next_offset, None);

    let first = ok(server.due_cards(Parameters(DueCardsInput {
        limit: 2,
        ..due_input()
    })));
    assert_eq!(first.cards.len(), 2);
    assert!(first.has_more);
    assert_eq!(first.next_offset, Some(2));

    let second = ok(server.due_cards(Parameters(DueCardsInput {
        offset: 2,
        ..due_input()
    })));
    assert_eq!(second.cards.len(), 1);
    assert!(!second.has_more);
}

#[test]
fn deck_config_and_rollover_tools_round_trip() {
    let (_directory, server) = mcp_server();
    let created = ok(server.create_deck(Parameters(CreateDeckInput {
        name: String::from("Limits"),
        confirm: true,
    })));

    let read = ok(server.get_deck_config(Parameters(GetDeckConfigInput {
        deck_id: Some(created.id),
        deck_name: None,
    })));
    assert_eq!(read.id, created.id);
    assert_eq!(read.name, "Limits");
    assert_eq!(read.new_per_day, 20);
    assert_eq!(read.reviews_per_day, 200);

    let written = ok(server.set_deck_config(Parameters(SetDeckConfigInput {
        deck_id: None,
        deck_name: Some(String::from("limits")),
        new_per_day: Some(5),
        reviews_per_day: Some(50),
        confirm: true,
    })));
    assert_eq!(written.id, created.id);
    assert_eq!(written.new_per_day, 5);
    assert_eq!(written.reviews_per_day, 50);

    let read = ok(server.get_deck_config(Parameters(GetDeckConfigInput {
        deck_id: None,
        deck_name: Some(String::from("Limits")),
    })));
    assert_eq!(read.new_per_day, 5);
    assert_eq!(read.reviews_per_day, 50);

    assert_eq!(
        ok(server.get_rollover(Parameters(GetRolloverInput {}))).hour,
        4
    );
    let written = ok(server.set_rollover(Parameters(SetRolloverInput {
        hour: 9,
        confirm: true,
    })));
    assert_eq!(written.hour, 9);
    assert_eq!(
        ok(server.get_rollover(Parameters(GetRolloverInput {}))).hour,
        9
    );
}

#[test]
fn deck_config_and_rollover_writes_need_confirmation() {
    let (_directory, server) = mcp_server();
    for error in [
        server
            .set_deck_config(Parameters(SetDeckConfigInput {
                deck_id: Some(1),
                deck_name: None,
                new_per_day: Some(5),
                reviews_per_day: None,
                confirm: false,
            }))
            .err()
            .unwrap(),
        server
            .set_rollover(Parameters(SetRolloverInput {
                hour: 9,
                confirm: false,
            }))
            .err()
            .unwrap(),
    ] {
        let ToolError::Call(error) = error else {
            panic!("unconfirmed writes must be tool errors");
        };
        assert_eq!(error.code(), ErrorCode::Message);
    }
    assert!(
        server
            .set_deck_config(Parameters(SetDeckConfigInput {
                deck_id: Some(1),
                deck_name: None,
                new_per_day: Some(10_000),
                reviews_per_day: None,
                confirm: true,
            }))
            .is_err()
    );
    assert!(
        server
            .set_deck_config(Parameters(SetDeckConfigInput {
                deck_id: Some(1),
                deck_name: None,
                new_per_day: None,
                reviews_per_day: None,
                confirm: true,
            }))
            .is_err()
    );
    assert!(
        server
            .set_rollover(Parameters(SetRolloverInput {
                hour: 24,
                confirm: true,
            }))
            .is_err()
    );
    assert_not_found(
        server
            .get_deck_config(Parameters(GetDeckConfigInput {
                deck_id: Some(999),
                deck_name: None,
            }))
            .err()
            .unwrap(),
    );
    assert_not_found(
        server
            .set_deck_config(Parameters(SetDeckConfigInput {
                deck_id: Some(999),
                deck_name: None,
                new_per_day: Some(5),
                reviews_per_day: None,
                confirm: true,
            }))
            .err()
            .unwrap(),
    );
}

#[test]
fn write_tools_reject_invalid_arguments_without_writing() {
    let (_directory, server) = mcp_server();
    let refused = server
        .add_note(Parameters(AddNoteInput {
            confirm: false,
            ..add_input("Front")
        }))
        .err()
        .unwrap();
    let ToolError::Call(error) = refused else {
        panic!("unconfirmed writes must be tool errors");
    };
    assert_eq!(error.code(), ErrorCode::Message);

    assert!(
        server
            .add_note(Parameters(AddNoteInput {
                fields: vec![String::new()],
                ..add_input("Front")
            }))
            .is_err()
    );
    assert!(
        server
            .add_note(Parameters(AddNoteInput {
                deck_id: None,
                deck_name: None,
                ..add_input("Front")
            }))
            .is_err()
    );
    assert!(
        server
            .add_note(Parameters(AddNoteInput {
                deck_name: Some(String::from("missing")),
                ..add_input("Front")
            }))
            .is_err()
    );
    assert!(
        server
            .find_cards(Parameters(FindCardsInput {
                query: String::new(),
                ..find_input("Front")
            }))
            .is_err()
    );
    assert!(
        server
            .due_cards(Parameters(DueCardsInput {
                limit: 0,
                ..due_input()
            }))
            .is_err()
    );
    assert!(
        server
            .due_cards(Parameters(DueCardsInput {
                offset: 100_001,
                ..due_input()
            }))
            .is_err()
    );
    assert!(
        server
            .answer_card(Parameters(AnswerCardInput {
                elapsed_ms: 4_294_967_296,
                ..answer_input(999)
            }))
            .is_err()
    );
}

#[test]
fn empty_default_deck_and_blank_extra_fields_are_supported() {
    let (_directory, server) = mcp_server();
    ok(server.create_deck(Parameters(CreateDeckInput {
        name: String::from("Study"),
        confirm: true,
    })));
    let mut input = add_input("Default front");
    input.deck_id = None;
    input.deck_name = Some(String::from("default"));
    input.fields[1] = String::new();
    let card_id = ok(server.add_note(Parameters(input))).card_ids[0];

    let due = ok(server.due_cards(Parameters(DueCardsInput {
        deck_id: Some(1),
        ..due_input()
    })));
    assert_eq!(due.cards[0].card.id, card_id);
    let stats = ok(server.stats(Parameters(StatsInput {
        deck_id: Some(1),
        now_secs: Some(1_000_000),
    })));
    assert_eq!(stats.stats.total_cards, 1);

    let page = ok(server.find_cards(Parameters(FindCardsInput {
        offset: 200_000,
        ..find_input("Default")
    })));
    assert_eq!(page.card_ids, Vec::<Id>::new());
    assert!(!page.has_more);
}

#[test]
fn missing_ids_and_decks_are_not_found() {
    let (_directory, server) = mcp_server();
    assert_not_found(
        server
            .get_card(Parameters(GetCardInput { id: 999 }))
            .err()
            .unwrap(),
    );
    assert_not_found(
        server
            .get_note(Parameters(GetNoteInput { id: 999 }))
            .err()
            .unwrap(),
    );
    assert_not_found(
        server
            .update_note(Parameters(UpdateNoteInput {
                id: 999,
                expected_modified: None,
                fields: None,
                tags: None,
                model_id: None,
                model_name: None,
                deck_id: Some(1),
                deck_name: None,
                confirm: true,
            }))
            .err()
            .unwrap(),
    );
    assert_not_found(
        server
            .due_cards(Parameters(DueCardsInput {
                deck_id: Some(999),
                ..due_input()
            }))
            .err()
            .unwrap(),
    );
    assert_not_found(
        server
            .stats(Parameters(StatsInput {
                deck_id: Some(999),
                now_secs: Some(1_000_000),
            }))
            .err()
            .unwrap(),
    );
}

fn added_note_id(server: &RankiMcp, card_id: Id) -> Id {
    let store = server.collection.lock().ok().unwrap();
    store.card(card_id).unwrap().unwrap().note_id
}

fn stored_note_count(server: &RankiMcp) -> usize {
    let store = server.collection.lock().ok().unwrap();
    store.find_cards("").unwrap().len()
}

#[test]
fn typst_add_note_stores_latex_and_reports_invalid_math() {
    let (_directory, server) = mcp_server_with_syntax(MathSyntax::Typst);
    let added = ok(server.add_note(Parameters(add_input("$x^2$"))));
    let note_id = added_note_id(&server, added.card_ids[0]);
    let note = ok(server.get_note(Parameters(GetNoteInput { id: note_id })));
    assert_eq!(note.fields, ["\\(x^2\\)", "Back"]);

    let before = stored_note_count(&server);
    let error = server
        .add_note(Parameters(add_input("$x^2")))
        .err()
        .unwrap();
    let ToolError::Call(inner) = error else {
        panic!("invalid math must be a tool call error");
    };
    assert_eq!(inner.code(), ErrorCode::InvalidData);
    let text = inner.to_string();
    assert!(text.contains("\"field\":0"), "{text}");
    assert_eq!(stored_note_count(&server), before);
}

#[test]
fn typst_update_note_converts_supplied_fields_only() {
    let (_directory, server) = mcp_server_with_syntax(MathSyntax::Typst);
    let added = ok(server.add_note(Parameters(add_input("$x^2$"))));
    let note_id = added_note_id(&server, added.card_ids[0]);
    let note = ok(server.get_note(Parameters(GetNoteInput { id: note_id })));
    let updated = ok(server.update_note(Parameters(UpdateNoteInput {
        id: note_id,
        expected_modified: Some(note.modified),
        fields: Some(vec![String::from("$y^2$"), String::from("$x^2$")]),
        tags: None,
        model_id: None,
        model_name: None,
        deck_id: None,
        deck_name: None,
        confirm: true,
    })));
    assert_eq!(updated.fields, ["\\(y^2\\)", "\\(x^2\\)"]);
}
