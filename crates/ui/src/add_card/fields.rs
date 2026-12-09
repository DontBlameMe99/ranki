//! Note fields: one labelled editor per field, its markup hints, and resets.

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

/// One labelled note field with its formatting bar.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "field identity, palette, and editor styling belong together"
)]
pub(super) fn field_box(
    state: &AppState,
    kit: &kit::Kit,
    colors: Palette,
    index: usize,
    name: &str,
) -> El {
    let add = &state.add;
    let invalid = add.errors.contains_key("fields")
        || add.errors.contains_key(&format!("field:{index}"))
        || add.errors.contains_key(&format!("math:{index}"));
    let focused = add.fields.get(index).is_some_and(|field| field.focused);
    let model = state.models.get(add.model_index);
    let cloze = model.is_some_and(NoteModel::is_cloze);
    let occlusion = model.is_some_and(NoteModel::is_image_occlusion);
    let occlusion_field = occlusion && (index == 2 || index == 3);
    let back_extra = name.eq_ignore_ascii_case("Back Extra");
    let display_name = if back_extra { "Back extra" } else { name };
    let placeholder = if back_extra {
        "Notes shown on the back of every card"
    } else {
        name
    };
    let hint = (!occlusion && back_extra).then_some("Optional");
    let mut field_kit = kit.clone();
    field_kit.metrics.text_area = Some(rune_kit::TextAreaMetrics {
        style: if occlusion_field {
            s::occlusion_text()
        } else {
            s::field_text()
        },
        padding: s::FIELD_PAD.px(),
    });
    field_kit.metrics.text_area_min_height = Some(0.0);
    if occlusion_field {
        field_kit.c.text_base = colors.subtext;
    }
    let min_height = if occlusion_field {
        s::OCCLUSION_TEXT_MIN_H
    } else if name.eq_ignore_ascii_case("Back Extra") {
        s::BACK_MIN_H
    } else {
        s::FIELD_MIN_H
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
    if cloze && !occlusion {
        let field = add.fields.get(index).unwrap_or(&add.fallback_field);
        editor = editor.spans(cloze_marker_spans(&field.text, colors));
    }
    let mut editor_el = editor.build(&field_kit).min_h(min_height);
    if occlusion_field {
        editor_el = editor_el.color(colors.subtext);
    }
    let outline = if invalid {
        colors.red
    } else if focused {
        colors.mauve
    } else {
        colors.surface0
    };
    let mut body = col()
        .min_h(min_height)
        .rounded(Rounding::Panel)
        .clipped(Rounding::Panel)
        .fill(colors.base)
        .child(toolbar(state, colors, index));
    body = body.child(editor_el);
    let field_error = add
        .errors
        .get(&format!("field:{index}"))
        .or_else(|| add.errors.get(&format!("math:{index}")));
    if let Some(error) = field_error {
        body = body.child(
            validation(error, colors)
                .pad_x(Space::BLOCK)
                .pad_b(Space::GROUP),
        );
    }
    // The body paints over the frame's edge, so the border is drawn again
    // above it: a filled child such as the toolbar would otherwise wash out
    // the corner arcs.
    let box_el = col()
        .key(format!("add-field-{index}"))
        .rounded(Rounding::Panel)
        .child(body)
        .child(
            el().absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .rounded(Rounding::Panel)
                .rim(outline)
                .a11y_hidden(),
        );
    components::text_field(
        col()
            .gap_by(Space::GROUP)
            .child(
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
                    })),
            )
            .child(box_el),
    )
}

pub(super) fn field_at(add: &mut State, index: usize) -> &mut TextEdit {
    add.fields.get_mut(index).unwrap_or(&mut add.fallback_field)
}

/// Rebuilds the field editors when the note type changes.
pub(super) fn reset_fields(state: &mut AppState) {
    let names = state
        .models
        .get(state.add.model_index)
        .map(|model| model.fields.clone())
        .unwrap_or_default();
    let previous = take(&mut state.add.fields);
    state.add.fields = names
        .into_iter()
        .enumerate()
        .map(|(index, _)| {
            let mut field = TextEdit::default();
            if let Some(old) = previous.get(index) {
                field.replace_text(old.text.clone());
                field.set_caret(field.text.len());
            }
            field
        })
        .collect();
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
