#[cfg(test)]
use crate::card_view::content::MathKind;
use ranki_model::template::{
    FieldValues, TypePrompt, find_field, render_template,
};
use ranki_model::{Card, Note, NoteModel};

use crate::card_view::{
    content::{CardBlock, Side, TextRun},
    math,
    media::{MediaKind, MediaRef, media_refs},
    occlusion::{MaskOverlay, occlusion_overlays},
    runs::parse_content,
    typing::{Typing, strip_expected},
};

#[derive(Clone, Debug, Default)]
pub struct Rendered {
    pub text: String,
    pub runs: Vec<TextRun>,
    pub blocks: Vec<CardBlock>,
    pub(super) math: math::PreparedMath,
    pub media: Vec<MediaRef>,
    pub masks: Vec<MaskOverlay>,
    pub occlusion: Option<MediaRef>,
    pub typing: Option<Typing>,
    pub side: Side,
    pub text_size: f32,
    pub css: crate::card_view::css::CardCss,
}

impl Rendered {
    #[cfg(test)]
    pub(crate) fn math_prepared(&self, source: &str, block: bool) -> bool {
        let kind = if block {
            MathKind::Block
        } else {
            MathKind::Inline
        };
        self.math.holds(source, kind)
    }

    #[must_use]
    pub fn with_size(mut self, size_px: f32) -> Self {
        self.text_size = size_px;
        self
    }
}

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

#[must_use]
pub fn render(
    cache: &mut Cache,
    model: &NoteModel,
    note: &Note,
    card: &Card,
    side: Side,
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
    // Stock CSS sizes cards at 20px, so other sizes scale against the stage size the view would otherwise choose.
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
fn occlusion_field(field: &str) -> bool {
    field.contains("image-occlusion:")
        && !ranki_model::parse_image_occlusion_field(field)
            .shapes
            .is_empty()
}
fn is_occlusion(model: &NoteModel, note: &Note) -> bool {
    model.is_image_occlusion()
        || note.fields.iter().any(|field| occlusion_field(field))
}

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

    use super::{Cache, render};
    use crate::card_view::{
        content::{CardBlock, Side},
        fixtures::{card, model, note},
    };

    #[test]
    fn renders_cloze_conditional_and_code_blocks() {
        let cloze_model = model(
            &["Text", "Extra"],
            "{{Text}}{{#Extra}}<pre><code class=\"language-rust\">let x = 1;</code></pre>{{/Extra}}",
            "{{Text}}",
            true,
        );
        let cloze_card = card(0);
        let rendered = render(
            &mut Cache::new(),
            &cloze_model,
            &note(&["{{c1::hidden}}", "yes"]),
            &cloze_card,
            Side::Question,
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
        let occlusion_model = model(
            &["Occlusion", "Image", "Header"],
            "<div style=\"display: none\">{{cloze:Occlusion}}</div>{{Image}}",
            "{{Image}}",
            true,
        );
        let rendered = render(
            &mut Cache::new(),
            &occlusion_model,
            &note(&[
                "{{c1::image-occlusion:rect:left=0.1:top=0.1:width=0.2:height=0.2}}",
                "<img src=\"pic.png\">",
                "",
            ]),
            &card(0),
            Side::Question,
        );
        assert_eq!(rendered.masks.len(), 1);
        assert!(!rendered.text.contains("image-occlusion:"));
        assert!(rendered.occlusion.is_some());
    }
}
