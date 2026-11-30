//! Live preview of the draft: both card sides and their media.

use ranki_model::{Card, CardQueue, CardType, Note};
use rune::{Color, El, Span, col, rich, row, text};

use crate::{
    app::State as AppState,
    card_view::{self, Side, TextRun},
    components,
    theme::Palette,
};

use super::Preview;
use super::style as s;

#[expect(
    clippy::too_many_lines,
    reason = "preview panel composes the two card sides and their media"
)]
pub(super) fn preview_panel(state: &AppState, colors: Palette) -> El {
    let fields: Vec<String> = state
        .add
        .fields
        .iter()
        .map(|field| field.text.clone())
        .collect();
    let cards = state
        .models
        .get(state.add.model_index)
        .map_or(0, |model| model.card_ordinals(&fields).len());
    let mut panel = col()
        .key("add-preview")
        .gap(s::PREVIEW_GAP)
        .padding(s::PREVIEW_PAD)
        .radius(s::PREVIEW_RADIUS)
        .fill(colors.surface0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .justify_between()
                .child(
                    text("Preview")
                        .font(s::preview_heading())
                        .color(colors.text),
                )
                .child(
                    text(format!(
                        "{cards} {}",
                        if cards == 1 { "card" } else { "cards" }
                    ))
                    .font(s::footer_muted())
                    .color(colors.subtext),
                ),
        );
    let Some(preview) = state.add.preview.as_ref() else {
        let blocked = state
            .add
            .errors
            .iter()
            .find(|(key, _)| {
                key.starts_with("field:") || key.starts_with("math:")
            })
            .map(|(_, message)| message.clone());
        let (message, color) = blocked.map_or_else(
            || (String::from("Preview appears as you type"), colors.subtext),
            |message| (message, colors.red),
        );
        return panel.child(
            text(message)
                .font(s::footer_muted())
                .color(color)
                .wrap_anywhere()
                .w_full(),
        );
    };
    let max_width = s::PREVIEW_W - 2.0 * s::PREVIEW_PAD;
    let mut question_spans =
        run_spans(&preview.question.text, &preview.question.runs);
    for span in bracket_spans(&preview.question.text, colors.mauve) {
        question_spans.push(span);
    }
    question_spans.sort_by_key(|span| span.start);
    panel = panel.child(preview_body(
        &preview.question.text,
        question_spans,
        colors.text,
        s::PREVIEW_QUESTION_MIN_H,
    ));
    if !preview.question.media.is_empty() {
        panel = panel.child(card_view::media_column(
            state,
            &preview.question.media,
            colors,
            120.0,
            max_width,
        ));
    }
    panel =
        panel
            .child(components::divider(colors.surface1))
            .child(preview_body(
                &preview.answer.text,
                answer_spans(
                    &preview.question.text,
                    &preview.answer.text,
                    colors.mauve,
                ),
                colors.text,
                0.0,
            ));
    if !preview.answer.media.is_empty() {
        panel = panel.child(card_view::media_column(
            state,
            &preview.answer.media,
            colors,
            120.0,
            max_width,
        ));
    }
    panel
}
#[expect(
    clippy::too_many_arguments,
    reason = "preview text, spans, ink, and height belong together"
)]
fn preview_body(
    content: &str,
    spans: Vec<Span>,
    base: Color,
    min_height: f32,
) -> El {
    rich(content.to_owned(), spans)
        .font(s::preview_body())
        .color(base)
        .wrap_anywhere()
        .w_full()
        .min_h(min_height)
}

fn run_spans(content: &str, runs: &[TextRun]) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut cursor = 0usize;
    for run in runs {
        let start = cursor;
        cursor = cursor.saturating_add(run.text.len());
        if start >= content.len() {
            break;
        }
        if let Some(color) = run.foreground {
            spans
                .push(Span::new(start, cursor.min(content.len())).color(color));
        }
    }
    spans
}

fn bracket_spans(content: &str, ink: Color) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut cursor = 0usize;
    while let Some(relative) =
        content.get(cursor..).and_then(|rest| rest.find('['))
    {
        let open = cursor.saturating_add(relative);
        let Some(close) = content
            .get(open..)
            .and_then(|rest| rest.find(']'))
            .map(|at| open.saturating_add(at).saturating_add(1))
        else {
            break;
        };
        spans.push(Span::new(open, close).color(ink).weight(600.0));
        cursor = close;
    }
    spans
}

fn answer_spans(question: &str, answer: &str, ink: Color) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut q = 0usize;
    let mut a = 0usize;
    while let Some(relative) = question.get(q..).and_then(|rest| rest.find('['))
    {
        let open = q.saturating_add(relative);
        let Some(close) = question
            .get(open..)
            .and_then(|rest| rest.find(']'))
            .map(|at| open.saturating_add(at).saturating_add(1))
        else {
            break;
        };
        let before = question.get(q..open).unwrap_or("");
        a = after_text(answer, before, a);
        let next = question
            .get(close..)
            .and_then(|rest| rest.find('['))
            .map_or(question.len(), |at| close.saturating_add(at));
        let after = question.get(close..next).unwrap_or("");
        let end = if after.is_empty() {
            answer.len()
        } else {
            find_text(answer, after, a).unwrap_or(answer.len())
        };
        if a < end {
            spans.push(Span::new(a, end).color(ink).weight(700.0));
        }
        a = end;
        q = next;
    }
    spans
}

fn find_text(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(from);
    }
    haystack
        .get(from..)
        .and_then(|rest| rest.find(needle))
        .map(|at| from.saturating_add(at))
}

fn after_text(haystack: &str, needle: &str, from: usize) -> usize {
    find_text(haystack, needle, from).map_or(from, |at| {
        at.saturating_add(needle.len()).min(haystack.len())
    })
}

/// Reparses the draft into card bodies for the preview rail.
pub(super) fn update_preview(state: &mut AppState) {
    let fields: Vec<String> = state
        .add
        .fields
        .iter()
        .map(|field| field.text.clone())
        .collect();
    let syntax = state.add.draft_syntax(state.options.math_syntax);
    let stored_fields =
        match ranki_math::to_storage(syntax, &fields, &state.add.loaded_fields)
        {
            Ok(converted) => converted,
            Err(errors) => {
                state.add.preview = None;
                state.add.errors.retain(|key, _| !key.starts_with("math:"));
                for error in errors {
                    state
                        .add
                        .errors
                        .insert(format!("math:{}", error.field), error.message);
                }
                return;
            }
        };
    state.add.errors.retain(|key, _| !key.starts_with("math:"));
    if stored_fields.iter().all(|value| value.trim().is_empty()) {
        state.add.preview = None;
        return;
    }
    let Some(model) = state.models.get(state.add.model_index).cloned() else {
        state.add.preview = None;
        return;
    };
    state.add.revision = state.add.revision.wrapping_add(1);
    let id = i64::try_from(state.add.revision % 1_000_000).unwrap_or_default();
    let note = Note {
        id,
        guid: String::new(),
        model_id: model.id,
        modified: 0,
        usn: 0,
        tags: state.add.tag_chips.clone(),
        fields: stored_fields.clone(),
        sort_field: stored_fields.first().cloned().unwrap_or_default(),
        checksum: 0,
        flags: 0,
        data: String::new(),
    };
    let card = Card {
        id: 0,
        note_id: id,
        deck_id: state.add.deck_id.unwrap_or_default(),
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
    let question =
        card_view::render_preview(&model, &note, card.ordinal, Side::Question);
    let answer =
        card_view::render_preview(&model, &note, card.ordinal, Side::Answer);
    state.add.preview = Some(Preview { question, answer });
}
