#[cfg(test)]
use crate::card_view::content::MathKind;
use ranki_model::template::{
    FieldValues, TypePrompt, find_field, render_template,
};
use ranki_model::{
    Card, Note, NoteModel, cloze_ordinal,
    image_occlusion::{ImageOcclusionField, ShapeKind, ShapeMask},
    occlusion::{parse_ratio, parse_scale},
    parse_image_occlusion_field,
};

use crate::card_view::{
    content::{CardBlock, Side, TextRun},
    css::CardCss,
    math,
    media::{MediaKind, MediaRef, media_refs},
    runs::ContentParser,
    typing::{CaseMatching, Normalization, Typing, strip_expected},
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
    pub css: CardCss,
}

impl Rendered {
    #[cfg(test)]
    pub fn math_prepared(&self, source: &str, block: bool) -> bool {
        let kind = if block {
            MathKind::Block
        } else {
            MathKind::Inline
        };
        self.math.holds(source, kind)
    }

    #[must_use]
    pub const fn with_size(mut self, size_px: f32) -> Self {
        self.text_size = size_px;
        self
    }
}

#[derive(Clone, Copy)]
pub struct CardView<'a> {
    model: &'a NoteModel,
    note: &'a Note,
    ordinal: u16,
    side: Side,
}

impl<'a> CardView<'a> {
    #[must_use]
    pub const fn new(model: &'a NoteModel, note: &'a Note) -> Self {
        Self {
            model,
            note,
            ordinal: 0,
            side: Side::Question,
        }
    }

    #[must_use]
    pub const fn page(mut self, ordinal: u16, side: Side) -> Self {
        self.ordinal = ordinal;
        self.side = side;
        self
    }

    #[must_use]
    pub const fn card(self, card: &Card, side: Side) -> Self {
        self.page(card.ordinal, side)
    }

    #[must_use]
    pub fn build(self) -> Rendered {
        let Some(output) = self.template_output() else {
            return Rendered {
                text: String::from("This note has no template."),
                side: self.side,
                ..Rendered::default()
            };
        };
        let typing = output
            .prompt
            .and_then(|type_prompt| self.typing_answer(&type_prompt));
        let mut preparer = math::MathPreparer::default();
        let (text, runs, blocks) = ContentParser::new(&output.source)
            .cloze(self.model.is_cloze())
            .page(self.ordinal, self.side)
            .parse(Some(&mut preparer));
        let masks = self.masks();
        let media = media_refs(&output.source);
        let occlusion = self.occlusion();
        let css = CardCss::parse(&self.model.css);
        // Stock CSS sizes cards at 20px, so other sizes scale against the stage size the view would otherwise choose.
        let text_size = css
            .font_size
            .map_or(0.0, |size| text_size_for(size, self.side));
        Rendered {
            text,
            runs,
            blocks,
            math: preparer.finish(),
            media,
            masks,
            occlusion,
            typing,
            side: self.side,
            text_size,
            css,
        }
    }

    fn masks(&self) -> Vec<MaskOverlay> {
        if !self.is_occlusion() {
            return Vec::new();
        }
        self.note
            .fields
            .iter()
            .find(|field| occlusion_field(field))
            .map(|field| occlusion_overlays(field, self.ordinal, self.side))
            .unwrap_or_default()
    }

    fn occlusion(&self) -> Option<MediaRef> {
        if !self.is_occlusion() {
            return None;
        }
        let image_field = find_field(
            FieldValues::new(&self.model.fields, &self.note.fields),
            "Image",
        )
        .or_else(|| self.note.fields.get(1).map(String::as_str));
        image_field.and_then(|field| {
            media_refs(field)
                .into_iter()
                .find(|media| media.kind == MediaKind::Image)
        })
    }

    fn typing_answer(&self, prompt: &TypePrompt) -> Option<Typing> {
        let fields = FieldValues::new(&self.model.fields, &self.note.fields);
        let value = find_field(fields, &prompt.field)?;
        (!value.is_empty()).then(|| Typing {
            normalization: Normalization::from_combining(prompt.combining()),
            case_matching: CaseMatching::from_ignore_case(prompt.ignore_case()),
            expected: strip_expected(value),
        })
    }

    fn template_output(&self) -> Option<TemplateOutput> {
        let template = self.model.template_for(self.ordinal)?;
        let format = match self.side {
            Side::Question => template.question_format.as_str(),
            Side::Answer => template.answer_format.as_str(),
        };
        let source = if self.is_occlusion() {
            format.replace("{{cloze:Occlusion}}", "")
        } else {
            format.to_owned()
        };
        let fields = FieldValues::new(&self.model.fields, &self.note.fields);
        let front = self.front_template(template, fields);
        let (rendered, prompt) = render_template(&source, fields, &front);
        Some(TemplateOutput {
            source: rendered,
            prompt,
        })
    }

    fn front_template(
        &self,
        template: &ranki_model::CardTemplate,
        fields: FieldValues<'_>,
    ) -> String {
        if self.side != Side::Question {
            return String::new();
        }
        let question = if self.is_occlusion() {
            template.question_format.replace("{{cloze:Occlusion}}", "")
        } else {
            template.question_format.clone()
        };
        render_template(&question, fields, "").0
    }

    fn is_occlusion(&self) -> bool {
        self.model.is_image_occlusion()
            || self.note.fields.iter().any(|field| occlusion_field(field))
    }
}

struct TemplateOutput {
    source: String,
    prompt: Option<TypePrompt>,
}

fn occlusion_field(field: &str) -> bool {
    field.contains("image-occlusion:")
        && !ranki_model::parse_image_occlusion_field(field)
            .shapes
            .is_empty()
}

fn text_size_for(font_px: f32, side: Side) -> f32 {
    let base_size = if side == Side::Question { 48.0 } else { 32.0 };
    (base_size * font_px / 20.0).clamp(10.0, 120.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CacheKey {
    note_id: i64,
    modified: i64,
    ordinal: u16,
    side: Side,
}

impl CacheKey {
    const fn of(view: CardView<'_>) -> Self {
        Self {
            note_id: view.note.id,
            modified: view.note.modified,
            ordinal: view.ordinal,
            side: view.side,
        }
    }
}

#[derive(Default)]
pub struct Cache {
    rendered: Vec<(CacheKey, Rendered)>,
}

impl Cache {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            rendered: Vec::new(),
        }
    }

    #[must_use]
    pub fn render(&mut self, view: CardView<'_>) -> Rendered {
        let key = CacheKey::of(view);
        if let Some((_, rendered)) =
            self.rendered.iter().find(|(entry, _)| *entry == key)
        {
            return rendered.clone();
        }
        let rendered = view.build();
        self.rendered.push((key, rendered.clone()));
        if self.rendered.len() > 64 {
            let _ = self.rendered.remove(0);
        }
        rendered
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskState {
    Active,
    InactiveOccluding,
    Inactive,
}

impl MaskState {
    pub(super) const fn is_active(self) -> bool {
        matches!(self, Self::Active)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaskOverlay {
    pub shape: ShapeKind,
    pub ordinals: Vec<u32>,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub points: Vec<(f32, f32)>,
    pub text: Option<String>,
    pub font_size: f32,
    pub state: MaskState,
}

#[must_use]
pub fn occlusion_overlays(
    occlusion: &str,
    ordinal: u16,
    side: Side,
) -> Vec<MaskOverlay> {
    let ImageOcclusionField { shapes, .. } =
        parse_image_occlusion_field(occlusion);
    shapes
        .into_iter()
        .map(|mask| overlay_for(&mask, ordinal))
        .filter(|mask| match side {
            Side::Question => true,
            Side::Answer => {
                mask.state != MaskState::Inactive
                    || mask.shape == ShapeKind::Text
            }
        })
        .collect()
}

fn overlay_for(mask: &ShapeMask, ordinal: u16) -> MaskOverlay {
    let active = mask
        .ordinals
        .iter()
        .any(|number| cloze_ordinal(*number) == Some(ordinal));
    let property =
        |key: &str| mask.properties.get(key).and_then(|v| parse_ratio(v));
    let left = property("left").unwrap_or(0.0);
    let top = property("top").unwrap_or(0.0);
    let width = property("width")
        .unwrap_or_else(|| property("rx").map_or(0.2, |radius| radius * 2.0));
    let height = property("height")
        .unwrap_or_else(|| property("ry").map_or(0.1, |radius| radius * 2.0));
    let points = mask
        .properties
        .get("points")
        .map(|value| parse_points(value))
        .unwrap_or_default();
    let text = mask.properties.get("text").cloned();
    let font_size = property("fs").unwrap_or(0.05)
        * mask
            .properties
            .get("scale")
            .and_then(|value| parse_scale(value))
            .unwrap_or(1.0);
    let occlude_inactive = mask.properties.get("oi").is_some_and(|v| v == "1");
    MaskOverlay {
        shape: mask.shape,
        ordinals: mask.ordinals.clone(),
        left,
        top,
        width,
        height,
        points,
        text,
        font_size,
        state: if active {
            MaskState::Active
        } else if occlude_inactive {
            MaskState::InactiveOccluding
        } else {
            MaskState::Inactive
        },
    }
}

fn parse_points(text: &str) -> Vec<(f32, f32)> {
    text.split_whitespace()
        .filter_map(|pair| {
            let (x, y) = pair.split_once(',')?;
            Some((parse_ratio(x)?, parse_ratio(y)?))
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::{Cache, CardView};
    use crate::card_view::{
        content::{CardBlock, Side},
        fixtures::{card, model, note},
    };

    #[test]
    fn renders_cloze_conditional_and_code_blocks() {
        let cloze_model = model(
            &["Text", "Extra"],
            (
                "{{Text}}{{#Extra}}<pre><code class=\"language-rust\">let x = 1;</code></pre>{{/Extra}}",
                "{{Text}}",
            ),
            true,
        );
        let cloze_card = card(0);
        let rendered = Cache::new().render(
            CardView::new(&cloze_model, &note(&["{{c1::hidden}}", "yes"]))
                .card(&cloze_card, Side::Question),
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
            (
                "<div style=\"display: none\">{{cloze:Occlusion}}</div>{{Image}}",
                "{{Image}}",
            ),
            true,
        );
        let rendered = Cache::new().render(
            CardView::new(
                &occlusion_model,
                &note(&[
                    "{{c1::image-occlusion:rect:left=0.1:top=0.1:width=0.2:height=0.2}}",
                    "<img src=\"pic.png\">",
                    "",
                ]),
            )
            .card(&card(0), Side::Question),
        );
        assert_eq!(rendered.masks.len(), 1);
        assert!(!rendered.text.contains("image-occlusion:"));
        assert!(rendered.occlusion.is_some());
    }
}
