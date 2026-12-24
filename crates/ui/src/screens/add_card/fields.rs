use std::mem::take;

use ranki_model::NoteModel;
use rune::{El, Span, TextEdit, col, el, row, text};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components,
    theme::{self, Bordered, Palette, Rounding},
};

use super::State;
use super::markup::toolbar;
use super::preview::update_preview;
use super::save::validation;
use super::style as s;
use crate::theme::Pad;
use crate::theme::Space;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FieldMode {
    Occlusion,
    ClozeBackExtra,
    Cloze,
    BackExtra,
    Standard,
}

impl FieldMode {
    const fn min_height(self) -> f32 {
        match self {
            Self::Occlusion => s::OCCLUSION_TEXT_MIN_H,
            Self::ClozeBackExtra | Self::BackExtra => s::BACK_MIN_H,
            Self::Cloze | Self::Standard => s::FIELD_MIN_H,
        }
    }

    const fn is_occlusion(self) -> bool {
        matches!(self, Self::Occlusion)
    }

    const fn has_cloze_spans(self) -> bool {
        matches!(self, Self::Cloze | Self::ClozeBackExtra)
    }
}

pub(super) struct FieldBox<'a> {
    pub(super) state: &'a AppState,
    pub(super) kit: &'a kit::Kit,
    pub(super) colors: Palette,
    pub(super) index: usize,
    pub(super) name: &'a str,
}

impl FieldBox<'_> {
    fn mode(&self) -> (FieldMode, &str, Option<&'static str>) {
        let add = &self.state.add;
        let model = self.state.models.get(add.model_index);
        let cloze = model.is_some_and(NoteModel::is_cloze);
        let occlusion = model.is_some_and(NoteModel::is_image_occlusion);
        let occlusion_field = occlusion && (self.index == 2 || self.index == 3);
        let back_extra = self.name.eq_ignore_ascii_case("Back Extra");
        let display_name = if back_extra { "Back extra" } else { self.name };
        let hint = (!occlusion && back_extra).then_some("Optional");
        let mode = if occlusion_field {
            FieldMode::Occlusion
        } else if cloze && back_extra {
            FieldMode::ClozeBackExtra
        } else if cloze {
            FieldMode::Cloze
        } else if back_extra {
            FieldMode::BackExtra
        } else {
            FieldMode::Standard
        };
        (mode, display_name, hint)
    }

    pub(super) fn build(&self) -> El {
        let add = &self.state.add;
        let (mode, display_name, hint) = self.mode();
        let field = self.editor(add, mode);
        components::text_field(
            col()
                .gap_by(Space::GROUP)
                .child(self.label(display_name, hint))
                .child(field),
        )
    }

    fn label(&self, display_name: &str, hint: Option<&'static str>) -> El {
        let colors = self.colors;
        row()
            .w_full()
            .gap_by(Space::GROUP)
            .justify_between()
            .flex_wrap()
            .items_center()
            .child(
                text(display_name.to_owned())
                    .font(s::field_label())
                    .color(colors.subtext),
            )
            .children(hint.map(|value| {
                text(value.to_owned())
                    .font(s::font(13.0, 400.0))
                    .color(colors.subtext)
            }))
    }

    fn editor(&self, add: &State, mode: FieldMode) -> El {
        let colors = self.colors;
        let index = self.index;
        let invalid = add.errors.contains_key("fields")
            || add.errors.contains_key(&format!("field:{index}"))
            || add.errors.contains_key(&format!("math:{index}"));
        let focused = add.fields.get(index).is_some_and(|field| field.focused);
        let mut field_kit = self.kit.clone();
        if mode.is_occlusion() {
            field_kit.metrics.text_area = Some(rune_kit::TextAreaMetrics {
                style: s::occlusion_text(),
                padding: s::FIELD_PAD.px(),
            });
            field_kit.c.text_base = colors.subtext;
        }
        let min_height = mode.min_height();
        let back_extra = self.name.eq_ignore_ascii_case("Back Extra");
        let display_name = if back_extra { "Back extra" } else { self.name };
        let placeholder = if back_extra {
            "Notes shown on the back of every card"
        } else {
            self.name
        };
        let mut editor = kit::TextArea::new(
            add.fields.get(index).unwrap_or(&add.fallback_field),
        )
        .plain()
        .return_inserts_newline(true)
        .wrap_anywhere()
        .width(None)
        .rows(2)
        .placeholder(placeholder.to_owned())
        .label(display_name.to_owned())
        .on_edit(move |s: &mut AppState| field_at(&mut s.add, index))
        .on_change(move |s: &mut AppState, _| {
            s.add.errors.clear();
            update_preview(s);
        });
        if mode.has_cloze_spans() {
            let field = add.fields.get(index).unwrap_or(&add.fallback_field);
            editor = editor.spans(cloze_marker_spans(&field.text, colors));
        }
        let mut editor_el = editor.build(&field_kit).min_h(min_height);
        if mode.is_occlusion() {
            editor_el = editor_el.color(colors.subtext);
        }
        let outline = match (invalid, focused) {
            (true, _) => colors.red,
            (false, true) => colors.mauve,
            (false, false) => colors.surface0,
        };
        let body = col()
            .min_h(min_height)
            .rounded(Rounding::Panel)
            .clipped(Rounding::Panel)
            .fill(colors.base)
            .child(toolbar(self.state, colors, index))
            .child(editor_el);
        let with_error =
            field_with_error(body, FieldError { add, index, colors });
        col()
            .key(format!("add-field-{index}"))
            .rounded(Rounding::Panel)
            .child(with_error)
            .child(
                el().absolute(0.0, 0.0)
                    .w_full()
                    .h_full()
                    .rounded(Rounding::Panel)
                    .rim(outline)
                    .a11y_hidden(),
            )
    }
}

#[derive(Clone, Copy)]
struct FieldError<'a> {
    add: &'a State,
    index: usize,
    colors: Palette,
}

fn field_with_error(mut body: El, spec: FieldError<'_>) -> El {
    let FieldError { add, index, colors } = spec;
    let problem = add
        .errors
        .get(&format!("field:{index}"))
        .or_else(|| add.errors.get(&format!("math:{index}")));
    if let Some(message) = problem {
        body = body.child(
            validation(message, colors)
                .pad_x(Space::BLOCK)
                .pad_b(Space::GROUP),
        );
    }
    body
}

pub(super) fn field_at(add: &mut State, index: usize) -> &mut TextEdit {
    add.fields.get_mut(index).unwrap_or(&mut add.fallback_field)
}

pub(super) fn reset_fields(state: &mut AppState) {
    state.ui_add_card_fields_reset_fields();
}

fn cloze_marker_spans(content: &str, colors: Palette) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut cursor = 0usize;
    while let Some(found) =
        content.get(cursor..).and_then(|rest| rest.find("{{c"))
    {
        let start = cursor.saturating_add(found);
        let digits_start = start.saturating_add(3);
        let digits = content.get(digits_start..).map_or(0, |rest| {
            rest.bytes().take_while(u8::is_ascii_digit).count()
        });
        if digits == 0 {
            cursor = digits_start;
            continue;
        }
        let digits_end = digits_start.saturating_add(digits);
        if !content
            .get(digits_end..)
            .is_some_and(|rest| rest.starts_with("::"))
        {
            cursor = digits_end;
            continue;
        }
        let body_start = digits_end.saturating_add(2);
        let Some(close) =
            content.get(body_start..).and_then(|rest| rest.find("}}"))
        else {
            break;
        };
        let end = body_start.saturating_add(close).saturating_add(2);
        let ordinal = content[digits_start..digits_end]
            .parse::<usize>()
            .unwrap_or(1);
        let fill = if ordinal == 1 {
            theme::alpha(colors.mauve, 0.2)
        } else {
            theme::alpha(colors.blue, 0.2)
        };
        spans.push(Span::new(start, end).bg(fill, s::CLOZE_SPAN_PAD_X).color(
            if ordinal == 1 {
                colors.mauve
            } else {
                colors.blue
            },
        ));
        cursor = end;
    }
    spans
}

impl AppState {
    pub(super) fn ui_add_card_fields_reset_fields(&mut self) {
        let names = self
            .models
            .get(self.add.model_index)
            .map_or_default(|model| model.fields.clone());
        let previous = take(&mut self.add.fields);
        self.add.fields = names
            .into_iter()
            .enumerate()
            .map(|(index, _)| reset_field(previous.get(index)))
            .collect();
    }
}

fn reset_field(previous: Option<&TextEdit>) -> TextEdit {
    let mut field = TextEdit::default();
    if let Some(old) = previous {
        field.replace_text(old.text.clone());
        field.set_caret(field.text.len());
    }
    field
}
