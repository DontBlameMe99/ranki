//! Card bodies: one prepared body per note side, cached across frames.

use std::path::Path;

#[cfg(test)]
use crate::card_view::content::MathKind;
use ranki_model::{Card, Note, NoteModel};

use crate::card_view::{
    content::{CardBlock, Side, TextRun},
    math,
    media::{MediaKind, MediaRef, media_refs},
    occlusion::{MaskOverlay, occlusion_overlays},
    runs::parse_content,
    template::{FieldValues, TypePrompt, find_field, render_template},
    typing::{Typing, strip_expected},
};

/// A card body prepared for drawing: text, code, media, and occlusion data.
#[derive(Clone, Debug, Default)]
pub struct Rendered {
    pub text: String,
    pub runs: Vec<TextRun>,
    pub blocks: Vec<CardBlock>,
    /// Math prepared for this body, kept separately from the global cache.
    pub(super) math: math::PreparedMath,
    pub media: Vec<MediaRef>,
    pub masks: Vec<MaskOverlay>,
    /// Image behind image-occlusion masks, if the note has one.
    pub occlusion: Option<MediaRef>,
    /// The `{{type:Field}}` prompt this side asks for, if it has one.
    pub typing: Option<Typing>,
    pub side: Side,
    /// Overrides the size chosen by [`view`](crate::card_view::view) when
    /// nonzero.
    pub text_size: f32,
    /// The note type CSS subset this body honors.
    pub css: crate::card_view::css::CardCss,
}

impl Rendered {
    /// Whether the math in this body was rasterized.
    ///
    /// The view draws the picture and never asks again, so this only serves the
    /// checks that hold every screen to the same math.
    #[cfg(test)]
    pub(crate) fn math_prepared(&self, source: &str, block: bool) -> bool {
        let kind = if block {
            MathKind::Block
        } else {
            MathKind::Inline
        };
        self.math.holds(source, kind)
    }

    /// Selects the size used to draw this body.
    #[must_use]
    pub fn with_size(mut self, size_px: f32) -> Self {
        self.text_size = size_px;
        self
    }
}

/// Parsed and rasterized card bodies, reused across frames.
#[derive(Default)]
pub struct Cache {
    rendered: Vec<(i64, i64, u16, Side, Rendered)>,
}

impl Cache {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            rendered: Vec::new(),
        }
    }
}

/// Builds one side of a card for drawing.
#[must_use]
pub fn render(
    cache: &mut Cache,
    model: &NoteModel,
    note: &Note,
    card: &Card,
    side: Side,
    _media_dir: &Path,
) -> Rendered {
    let key = (note.id, note.modified, card.ordinal, side);
    if let Some((_, _, _, _, rendered)) =
        cache
            .rendered
            .iter()
            .find(|(id, modified, ordinal, entry_side, _)| {
                (*id, *modified, *ordinal, *entry_side) == key
            })
    {
        return rendered.clone();
    }
    let rendered = build(model, note, card.ordinal, side);
    cache
        .rendered
        .push((key.0, key.1, key.2, key.3, rendered.clone()));
    if cache.rendered.len() > 64 {
        let _ = cache.rendered.remove(0);
    }
    rendered
}

/// Builds one side of a card, with its math rasterized and ready to draw.
///
/// [`render`] adds the frame cache on top of this. The add-card preview calls
/// it directly so it draws the body a card draws.
#[must_use]
pub fn build(
    model: &NoteModel,
    note: &Note,
    ordinal: u16,
    side: Side,
) -> Rendered {
    let Some((rendered_source, prompt)) =
        template_output(model, note, ordinal, side)
    else {
        return Rendered {
            text: String::from("This note has no template."),
            side,
            ..Rendered::default()
        };
    };
    let typing = prompt.and_then(|prompt| typing_answer(model, note, &prompt));
    let mut preparer = math::MathPreparer::default();
    let (text, runs, blocks) = parse_content(
        &rendered_source,
        model.is_cloze(),
        ordinal,
        side,
        Some(&mut preparer),
    );
    let masks = if is_occlusion(model, note) {
        note.fields
            .iter()
            .find(|field| occlusion_field(field))
            .map(|field| occlusion_overlays(field, ordinal, side))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let media = media_refs(&rendered_source);
    let occlusion = if is_occlusion(model, note) {
        let image_field =
            find_field(FieldValues::new(&model.fields, &note.fields), "Image")
                .or_else(|| note.fields.get(1).map(String::as_str));
        image_field.and_then(|field| {
            media_refs(field)
                .into_iter()
                .find(|media| media.kind == MediaKind::Image)
        })
    } else {
        None
    };
    let css = crate::card_view::css::CardCss::parse(&model.css);
    // Stock CSS sizes cards at 20px, so other sizes scale against the
    // stage sizes the view would otherwise choose for this side.
    let text_size = css.font_size.map_or(0.0, |size| {
        let stage = if side == Side::Question { 48.0 } else { 32.0 };
        (stage * size / 20.0).clamp(10.0, 120.0)
    });
    Rendered {
        text,
        runs,
        blocks,
        math: preparer.finish(),
        media,
        masks,
        occlusion,
        typing,
        side,
        text_size,
        css,
    }
}
/// True when a field holds a supported occlusion marker. A bare substring
/// is not enough, so ordinary text mentioning the marker stays ordinary.
fn occlusion_field(field: &str) -> bool {
    field.contains("image-occlusion:")
        && !ranki_model::parse_image_occlusion_field(field)
            .shapes
            .is_empty()
}
/// Image occlusion by stock kind or name, or by an occlusion marker in a
/// field value. Imports can miss the stock kind, and those notes must draw
/// masks instead of showing the mask JSON as text.
fn is_occlusion(model: &NoteModel, note: &Note) -> bool {
    model.is_image_occlusion()
        || note.fields.iter().any(|field| occlusion_field(field))
}

/// The field a side asks for, compared the way Anki compares it.
///
/// Anki drops the filter when the field is empty, so an empty answer asks
/// nothing.
fn typing_answer(
    model: &NoteModel,
    note: &Note,
    prompt: &TypePrompt,
) -> Option<Typing> {
    let fields = FieldValues::new(&model.fields, &note.fields);
    let value = find_field(fields, &prompt.field)?;
    (!value.is_empty()).then(|| Typing {
        combining: prompt.combining,
        ignore_case: prompt.ignore_case,
        expected: strip_expected(value),
    })
}

fn template_output(
    model: &NoteModel,
    note: &Note,
    ordinal: u16,
    side: Side,
) -> Option<(String, Option<TypePrompt>)> {
    let template = model.template_for(ordinal)?;
    let source = match side {
        Side::Question => template.question_format.as_str(),
        Side::Answer => template.answer_format.as_str(),
    };
    let source = if is_occlusion(model, note) {
        source.replace("{{cloze:Occlusion}}", "")
    } else {
        source.to_owned()
    };
    let fields = FieldValues::new(&model.fields, &note.fields);
    let front = if side == Side::Question {
        let question = if is_occlusion(model, note) {
            template.question_format.replace("{{cloze:Occlusion}}", "")
        } else {
            template.question_format.clone()
        };
        render_template(&question, fields, "").0
    } else {
        String::new()
    };
    Some(render_template(&source, fields, &front))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Cache, render};
    use crate::card_view::{
        content::{CardBlock, Side},
        fixtures::{card, model, note},
    };

    #[test]
    fn renders_cloze_conditional_and_code_blocks() {
        let model = model(
            &["Text", "Extra"],
            "{{Text}}{{#Extra}}<pre><code class=\"language-rust\">let x = 1;</code></pre>{{/Extra}}",
            "{{Text}}",
            true,
        );
        let card = card(0);
        let rendered = render(
            &mut Cache::new(),
            &model,
            &note(&["{{c1::hidden}}", "yes"]),
            &card,
            Side::Question,
            Path::new(""),
        );
        assert!(rendered.text.contains("[…]"), "cloze must be masked");
        assert!(
            rendered
                .blocks
                .iter()
                .any(|block| matches!(block, CardBlock::Code { .. })),
            "code block must survive the template"
        );
        assert!(
            rendered.text.contains("let x = 1;"),
            "conditional must be included"
        );
    }

    #[test]
    fn occlusion_markers_draw_masks_without_the_stock_kind() {
        let model = model(
            &["Occlusion", "Image", "Header"],
            "<div style=\"display: none\">{{cloze:Occlusion}}</div>{{Image}}",
            "{{Image}}",
            true,
        );
        let rendered = render(
            &mut Cache::new(),
            &model,
            &note(&[
                "{{c1::image-occlusion:rect:left=0.1:top=0.1:width=0.2:height=0.2}}",
                "<img src=\"pic.png\">",
                "",
            ]),
            &card(0),
            Side::Question,
            Path::new(""),
        );
        assert_eq!(rendered.masks.len(), 1);
        assert!(!rendered.text.contains("image-occlusion:"));
        assert!(rendered.occlusion.is_some());
    }
}
