use ranki_model::{Card, CardQueue, CardType, Note};
use rune::{El, col, row, text};

use crate::{
    app::State as AppState,
    card_view::{self, Side},
    components,
    theme::{self, Bordered, Palette},
};

use super::Preview;
use super::style as s;
use crate::theme::Pad;
use crate::theme::Space;

pub(super) fn preview_panel(
    state: &AppState,
    colors: Palette,
    width: f32,
) -> El {
    PreviewPanel::new(state, colors, width).build()
}

struct PreviewPanel<'a> {
    state: &'a AppState,
    colors: Palette,
    width: f32,
    max_width: f32,
}

impl<'a> PreviewPanel<'a> {
    fn new(state: &'a AppState, colors: Palette, width: f32) -> Self {
        Self {
            state,
            colors,
            width,
            max_width: width - 2.0 * s::PREVIEW_PAD.px(),
        }
    }

    fn header(&self, cards: usize) -> El {
        let mut header = row()
            .w_full()
            .gap_by(Space::GROUP)
            .items_center()
            .justify_between()
            .child(
                text("Preview")
                    .font(s::preview_heading())
                    .color(self.colors.text),
            );
        if cards != 1 {
            header = header.child(
                text(format!("{cards} cards"))
                    .font(s::footer_muted())
                    .color(self.colors.subtext),
            );
        }
        header
    }

    fn build(&self) -> El {
        let fields: Vec<String> = self
            .state
            .add
            .fields
            .iter()
            .map(|field| field.text.clone())
            .collect();
        let cards = self
            .state
            .models
            .get(self.state.add.model_index)
            .map_or(0, |model| model.card_ordinals(&fields).len());
        let header = self.header(cards);
        let panel = col()
            .key("add-preview")
            .w(self.width)
            .gap_by(s::PREVIEW_GAP)
            .pad(s::PREVIEW_PAD)
            .rounded(theme::Rounding::Panel)
            .fill(self.colors.surface0)
            .child(header);
        let Some(preview) = self.state.add.preview.as_ref() else {
            return self.empty(panel);
        };
        self.filled(panel, preview)
    }

    fn empty(&self, panel: El) -> El {
        let blocked = self
            .state
            .add
            .errors
            .iter()
            .find(|(key, _)| {
                key.starts_with("field:") || key.starts_with("math:")
            })
            .map(|(_, message)| message.clone());
        let (message, color) = blocked.map_or_else(
            || {
                (
                    String::from("Preview appears as you type"),
                    self.colors.subtext,
                )
            },
            |message| (message, self.colors.red),
        );
        panel.child(
            text(message)
                .font(s::footer_muted())
                .color(color)
                .wrap_anywhere()
                .w_full(),
        )
    }

    fn filled(&self, mut panel: El, preview: &Preview) -> El {
        let colors = self.colors;
        panel = panel
            .child(self.body(&preview.question, s::PREVIEW_QUESTION_MIN_H));
        if preview.question.typing.is_some() {
            panel = panel.child(card_view::typing_box(
                self.state,
                self.max_width,
                text("Type the answer")
                    .font(s::preview_body())
                    .color(colors.overlay),
            ));
        }
        if !preview.question.media.is_empty() {
            panel = panel.child(
                card_view::MediaView::new(self.state, colors)
                    .size(120.0, self.max_width)
                    .column(&preview.question.media),
            );
        }
        panel = panel
            .child(components::divider(colors.surface1))
            .child(self.body(&preview.answer, 0.0));
        if let Some(typing) = &preview.answer.typing {
            panel = panel.child(
                card_view::TypingComparison::new(
                    self.state,
                    typing,
                    self.max_width,
                )
                .build(),
            );
        }
        if !preview.answer.media.is_empty() {
            panel = panel.child(
                card_view::MediaView::new(self.state, colors)
                    .size(120.0, self.max_width)
                    .column(&preview.answer.media),
            );
        }
        panel
    }

    fn body(&self, rendered: &card_view::Rendered, min_height: f32) -> El {
        let mut body = col().w_full().min_h(min_height);
        for part in card_view::BodyView::new(self.state, rendered)
            .font(s::preview_body())
            .width(self.max_width)
            .parts()
        {
            body = body.child(part);
        }
        body
    }
}

pub(super) fn update_preview(state: &mut AppState) {
    state.ui_add_card_preview_update_preview();
}

impl AppState {
    pub(super) fn ui_add_card_preview_update_preview(&mut self) {
        let fields: Vec<String> = self
            .add
            .fields
            .iter()
            .map(|field| field.text.clone())
            .collect();
        let syntax = self.add.draft_syntax(self.options.math_syntax);
        let stored_fields = match ranki_math::to_storage(
            syntax,
            &fields,
            &self.add.loaded_fields,
        ) {
            Ok(converted) => converted,
            Err(errors) => {
                self.show_math_errors(errors);
                return;
            }
        };
        self.add.errors.retain(|key, _| !key.starts_with("math:"));
        if stored_fields.iter().all(|value| value.trim().is_empty()) {
            self.add.preview = None;
            return;
        }
        let Some(model) = self.models.get(self.add.model_index).cloned() else {
            self.add.preview = None;
            return;
        };
        self.add.revision = self.add.revision.wrapping_add(1);
        let id =
            i64::try_from(self.add.revision % 1_000_000).unwrap_or_default();
        let note = Note {
            id,
            guid: String::new(),
            model_id: model.id,
            modified: 0,
            usn: 0,
            tags: self.add.tag_chips.clone(),
            fields: stored_fields.clone(),
            sort_field: stored_fields.first().cloned().unwrap_or_default(),
            checksum: 0,
            flags: 0,
            data: String::new(),
        };
        let card = Card {
            id: 0,
            note_id: id,
            deck_id: self.add.deck_id.unwrap_or_default(),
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
        let question = card_view::CardView::new(&model, &note)
            .card(&card, Side::Question)
            .build();
        let answer = card_view::CardView::new(&model, &note)
            .card(&card, Side::Answer)
            .build();
        self.add.preview = Some(Preview { question, answer });
    }
    fn show_math_errors(&mut self, errors: Vec<ranki_math::FieldError>) {
        self.add.preview = None;
        self.add.errors.retain(|key, _| !key.starts_with("math:"));
        for error in errors {
            self.add
                .errors
                .insert(format!("math:{}", error.field), error.message);
        }
    }
}
