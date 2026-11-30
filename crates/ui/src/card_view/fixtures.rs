//! Note, model, and card fixtures for the card rendering tests.

use ranki_model::{Card, CardTemplate, Note, NoteKind};

pub(super) fn model(
    fields: &[&str],
    question: &str,
    answer: &str,
    cloze: bool,
) -> ranki_model::NoteModel {
    ranki_model::NoteModel {
        id: 1,
        name: String::from("Test"),
        fields: fields.iter().map(|value| (*value).to_owned()).collect(),
        templates: vec![CardTemplate {
            name: String::from("Card 1"),
            question_format: question.to_owned(),
            answer_format: answer.to_owned(),
            ord: 0,
        }],
        css: String::new(),
        sort_field_index: 0,
        kind: if cloze {
            NoteKind::Cloze
        } else {
            NoteKind::Normal
        },
        original_stock_kind: None,
        field_tags: Vec::new(),
        template_ordinals: vec![0],
        raw_config: None,
        raw_json: None,
    }
}

pub(super) fn note(fields: &[&str]) -> Note {
    Note {
        id: 1,
        guid: String::new(),
        model_id: 1,
        modified: 0,
        usn: 0,
        tags: Vec::new(),
        fields: fields.iter().map(|value| (*value).to_owned()).collect(),
        sort_field: String::new(),
        checksum: 0,
        flags: 0,
        data: String::new(),
    }
}

pub(super) fn card(ordinal: u16) -> Card {
    Card {
        id: 0,
        note_id: 0,
        deck_id: 0,
        ordinal,
        modified: 0,
        usn: 0,
        card_type: ranki_model::CardType::New,
        queue: ranki_model::CardQueue::New,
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
    }
}
