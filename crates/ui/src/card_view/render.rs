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
    /// Natural pixel size, when the caller already knows it.
    pub occlusion_size: Option<(f32, f32)>,
    /// The `{{type:Field}}` prompt this side asks for, if it has one.
    pub typing: Option<Typing>,
    pub side: Side,
    /// Overrides the size chosen by [`view`](crate::card_view::view) when
    /// nonzero.
    pub text_size: f32,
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
    let masks = if model.is_image_occlusion() {
        note.fields
            .iter()
            .find(|field| field.contains("image-occlusion:"))
            .map(|field| occlusion_overlays(field, ordinal, side))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let media = media_refs(&rendered_source);
    let occlusion = if model.is_image_occlusion() {
        note.fields.get(1).and_then(|field| {
            media_refs(field)
                .into_iter()
                .find(|media| media.kind == MediaKind::Image)
        })
    } else {
        None
    };
    Rendered {
        text,
        runs,
        blocks,
        math: preparer.finish(),
        media,
        masks,
        occlusion,
        occlusion_size: None,
        typing,
        side,
        text_size: 0.0,
    }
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
    let source = if model.is_image_occlusion() {
        source.replace("{{cloze:Occlusion}}", "")
    } else {
        source.to_owned()
    };
    let fields = FieldValues::new(&model.fields, &note.fields);
    let front = if side == Side::Question {
        let question = if model.is_image_occlusion() {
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
    use std::{fmt::Write as _, path::Path, sync::Arc};

    use rune::{Color, ImageCache, TextStyle};

    use super::{Cache, build, render};
    use crate::card_view::{
        content::{CardBlock, MathKind, Side},
        fixtures::{card, model, note},
        math,
        typing::Typing,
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
    fn a_typing_card_asks_for_the_field_and_answers_with_it() {
        let typing = model(
            &["Front", "Back"],
            "{{Front}}\n\n{{type:Back}}",
            "{{FrontSide}}\n\n<hr id=answer>\n\n{{type:Back}}",
            false,
        );
        let note = note(&["Capital of France", "Paris"]);
        let question = build(&typing, &note, 0, Side::Question);
        assert!(
            !question.text.contains("Paris"),
            "the question must not give the answer away: {}",
            question.text
        );
        assert_eq!(
            question.typing,
            Some(Typing {
                combining: true,
                expected: String::from("Paris"),
            }),
            "the question asks for the typed field"
        );
        let answer = build(&typing, &note, 0, Side::Answer);
        assert!(
            !answer.text.contains("Paris"),
            "the comparison is drawn, not the field: {}",
            answer.text
        );
        assert!(
            answer.typing.is_some(),
            "the answer side compares what was typed"
        );
    }

    #[test]
    fn an_empty_typed_field_asks_nothing() {
        let typing = model(
            &["Front", "Back"],
            "{{Front}}\n\n{{type:Back}}",
            "{{Front}}\n\n{{type:Back}}",
            false,
        );
        let note = note(&["Capital of France", ""]);
        for side in [Side::Question, Side::Answer] {
            assert_eq!(build(&typing, &note, 0, side).typing, None, "{side:?}");
        }
    }

    #[test]
    fn a_card_without_the_filter_asks_nothing() {
        let basic =
            model(&["Front", "Back"], "{{Front}}", "{{Front}}{{Back}}", false);
        let note = note(&["Capital of France", "Paris"]);
        for side in [Side::Question, Side::Answer] {
            let rendered = build(&basic, &note, 0, side);
            assert_eq!(rendered.typing, None, "{side:?} has no answer box");
        }
    }

    #[test]
    fn rendered_math_survives_global_cache_eviction() {
        const FILLERS: usize = 120;
        let source = r"\frac{1}{2}";
        let mut field = format!("\\({source}\\)");
        for index in 0..FILLERS {
            let _ = write!(field, " \\(x^{{{index}}}\\)");
        }
        let model = model(&["Front"], "{{Front}}", "{{Front}}", false);
        let rendered = render(
            &mut Cache::new(),
            &model,
            &note(&[&field]),
            &card(0),
            Side::Question,
            Path::new(""),
        );

        for index in 0..FILLERS {
            assert!(
                math::prepare(&format!("y^{{{index}}}"), MathKind::Inline)
                    .is_some(),
                "filler {index} must render"
            );
        }

        let images = ImageCache::new(Arc::new(|| {}));
        assert!(
            math::prepared_element(
                Some(&images),
                &rendered.math,
                source,
                MathKind::Inline,
                Color::WHITE,
                TextStyle::new(32.0, 400.0),
            )
            .is_some(),
            "the rendered body must keep its own math after eviction"
        );
        assert!(
            math::prepared_element(
                Some(&images),
                &math::PreparedMath::default(),
                source,
                MathKind::Inline,
                Color::WHITE,
                TextStyle::new(32.0, 400.0),
            )
            .is_none(),
            "the global cache no longer holds this expression"
        );
    }

    #[test]
    fn preview_text_and_media_match_rendering() {
        let cases = [
            (
                "basic",
                model(
                    &["Front", "Back"],
                    "{{Front}}",
                    "{{Front}}: {{Back}}",
                    false,
                ),
                &["one", "two"][..],
            ),
            (
                "cloze",
                model(&["Text"], "{{Text}}", "{{Text}}", true),
                &["{{c1::hidden}} tail"][..],
            ),
            (
                "code",
                model(&["Front"], "{{Front}}", "{{Front}}", false),
                &[
                    "`inline`\n<script>hidden</script><pre><code>let x = 1;</code></pre>",
                ][..],
            ),
            (
                "media",
                model(&["Front"], "{{Front}}", "{{Front}}", false),
                &["<img src=\"flag.png\"> [sound:beep.mp3]"][..],
            ),
        ];
        for (name, model, fields) in cases {
            for side in [Side::Question, Side::Answer] {
                let full = render(
                    &mut Cache::new(),
                    &model,
                    &note(fields),
                    &card(0),
                    side,
                    Path::new(""),
                );
                let preview = build(&model, &note(fields), 0, side);
                assert_eq!(preview.text, full.text, "{name} {side:?} text");
                assert_eq!(preview.media, full.media, "{name} {side:?} media");
            }
        }
    }

    #[test]
    fn preview_bodies_carry_the_math_a_card_typesets() {
        let model = model(&["Front"], "{{Front}}", "{{Front}}", false);
        let expression = r"\sum_{n = 0}^8 (-1)^n";
        let fields = [r"\(\sum_{n = 0}^8 (-1)^n\)"];
        for side in [Side::Question, Side::Answer] {
            let preview = build(&model, &note(&fields), 0, side);
            assert!(
                preview.math.holds(expression, MathKind::Inline),
                "{side:?} preview must rasterize its math"
            );
        }
    }

    #[test]
    fn preview_runs_keep_colored_markup() {
        let model = model(&["Front"], "{{Front}}", "{{Front}}", false);
        let fields = ["<span style=\"color:#ff0000\">Red</span> tail"];
        for side in [Side::Question, Side::Answer] {
            let full = render(
                &mut Cache::new(),
                &model,
                &note(&fields),
                &card(0),
                side,
                Path::new(""),
            );
            let preview = build(&model, &note(&fields), 0, side);
            assert_eq!(preview.runs, full.runs, "{side:?} runs");
            assert!(
                preview.runs.iter().any(|run| run.foreground.is_some()),
                "{side:?} must keep the foreground color"
            );
        }
    }
}
