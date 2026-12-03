//! Live preview of the draft: both card sides and their media.

use ranki_model::{Card, CardQueue, CardType, Note};
use rune::{Color, El, col, row, text};

use crate::{
    app::State as AppState,
    card_view::{self, Side},
    components,
    theme::{self, Bordered, Palette},
};

use super::Preview;
use super::style as s;

#[expect(
    clippy::too_many_lines,
    reason = "preview panel composes the two card sides and their media"
)]
pub(super) fn preview_panel(
    state: &AppState,
    colors: Palette,
    width: f32,
) -> El {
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
        .w(width)
        .gap(s::PREVIEW_GAP)
        .padding(s::PREVIEW_PAD)
        .rounded(theme::Rounding::Panel)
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
    let max_width = width - 2.0 * s::PREVIEW_PAD;
    panel = panel.child(preview_body(
        state,
        &preview.question,
        colors.text,
        s::PREVIEW_QUESTION_MIN_H,
        max_width,
    ));
    if preview.question.typing.is_some() {
        panel = panel.child(card_view::typing_box(
            state,
            max_width,
            text("Type the answer")
                .font(s::preview_body())
                .color(colors.overlay),
        ));
    }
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
                state,
                &preview.answer,
                colors.text,
                0.0,
                max_width,
            ));
    if let Some(typing) = &preview.answer.typing {
        panel = panel
            .child(card_view::typing_comparison(state, typing, "", max_width));
    }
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
/// Draws one preview half the way a card draws it, so math is typeset.
#[expect(
    clippy::too_many_arguments,
    reason = "a preview body needs its state, rendering, ink, height, and width"
)]
fn preview_body(
    state: &AppState,
    rendered: &card_view::Rendered,
    base: Color,
    min_height: f32,
    max_width: f32,
) -> El {
    let mut body = col().w_full().min_h(min_height);
    for part in card_view::body_parts(
        state,
        rendered,
        base,
        s::preview_body(),
        max_width,
    ) {
        body = body.child(part);
    }
    body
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
        card_view::build(&model, &note, card.ordinal, Side::Question);
    let answer = card_view::build(&model, &note, card.ordinal, Side::Answer);
    state.add.preview = Some(Preview { question, answer });
}
