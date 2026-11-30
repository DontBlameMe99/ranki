#![expect(
    clippy::absolute_paths,
    clippy::excessive_nesting,
    clippy::map_unwrap_or,
    clippy::missing_const_for_fn,
    clippy::needless_pass_by_value,
    clippy::shadow_reuse,
    clippy::struct_excessive_bools,
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::type_complexity,
    reason = "the card pipeline and Rune view builders favor direct trees and plain data"
)]
//! Card bodies: note fields turned into drawable blocks.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Component, Path, PathBuf},
    rc::Rc,
};

use ranki_model::{Card, Note, NoteModel, image_occlusion::ShapeKind};
use rune::color::srgb_encode;
use rune::text::Span;
use rune::{
    Color, Cx, El, LineCap, Shape, SurfaceFit, TextStyle, canvas_with, col, el,
    rich, row, text,
};

use crate::{
    app::State as AppState,
    theme::{Palette, SPACE_GROUP, alpha},
};

mod markup;
mod math;

pub use markup::{
    CardBlock, CodeSpan, MathKind, MediaKind, MediaRef, TextSpan, TokenKind,
    blocks_text, card_blocks, cloze_segments, math_segments, media_refs,
    occlusion_overlays,
};

use markup::{MaskOverlay, is_empty_html, normalize_newlines, styled_text};

/// Which half of a card is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Question,
    Answer,
}

/// Parsed template node. Anki templates are a tiny language, not general HTML.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateNode {
    Text(String),
    Field {
        key: String,
        filters: Vec<String>,
    },
    Conditional {
        key: String,
        negated: bool,
        children: Vec<Self>,
    },
}

/// One piece of card text with its own color override.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextRun {
    pub text: String,
    pub foreground: Option<Color>,
    pub background: Option<Color>,
    /// Math source and kind when this run is a math expression.
    pub source: String,
    pub kind: MathKind,
    pub math: bool,
    /// Inline code rendered in the monospace font.
    pub code: bool,
}

/// A card body prepared for drawing: text, code, media, and occlusion data.
#[derive(Clone, Debug, Default)]
pub struct Rendered {
    pub text: String,
    pub runs: Vec<TextRun>,
    pub blocks: Vec<CardBlock>,
    /// Math prepared for this body, kept separately from the global cache.
    math: math::PreparedMath,
    pub media: Vec<MediaRef>,
    pub masks: Vec<MaskOverlay>,
    /// Image behind image-occlusion masks, if the note has one.
    pub occlusion: Option<MediaRef>,
    /// Natural pixel size, when the caller already knows it.
    pub occlusion_size: Option<(f32, f32)>,
    pub side: Side,
    /// Overrides the size chosen by [`view`] when nonzero.
    pub text_size: f32,
}

impl Rendered {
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

/// Parses `{{Field}}`, `{{cloze:Text}}` and `{{#Field}}` sections.
#[must_use]
pub fn parse_template(template: &str) -> Vec<TemplateNode> {
    let mut roots = Vec::new();
    let mut stack: Vec<(String, bool, Vec<TemplateNode>)> = Vec::new();
    let mut cursor = 0usize;
    while let Some(relative) =
        template.get(cursor..).and_then(|rest| rest.find("{{"))
    {
        let start = cursor.saturating_add(relative);
        let text = template.get(cursor..start).unwrap_or("");
        if !text.is_empty() {
            push_node(
                &mut stack,
                &mut roots,
                TemplateNode::Text(text.to_owned()),
            );
        }
        let Some(after) = template.get(start.saturating_add(2)..) else {
            break;
        };
        let Some(end) = after.find("}}") else {
            push_node(
                &mut stack,
                &mut roots,
                TemplateNode::Text(
                    template.get(start..).unwrap_or("").to_owned(),
                ),
            );
            cursor = template.len();
            break;
        };
        let raw = after.get(..end).unwrap_or("").trim();
        cursor = start
            .saturating_add(2)
            .saturating_add(end)
            .saturating_add(2);
        if let Some(key) = raw.strip_prefix('/') {
            if let Some((owner, negated, children)) = stack.pop() {
                if owner == key {
                    push_node(
                        &mut stack,
                        &mut roots,
                        conditional_node(owner, negated, children),
                    );
                } else {
                    push_node(
                        &mut stack,
                        &mut roots,
                        conditional_node(owner, negated, children),
                    );
                    if let Some((outer, outer_negated, outer_children)) =
                        stack.pop()
                    {
                        stack.push((outer, outer_negated, outer_children));
                    }
                }
            }
            continue;
        }
        if let Some(key) = raw.strip_prefix('#') {
            stack.push((key.to_owned(), false, Vec::new()));
            continue;
        }
        if let Some(key) = raw.strip_prefix('^') {
            stack.push((key.to_owned(), true, Vec::new()));
            continue;
        }
        let (key, filters) = match raw.split_once(':') {
            Some((filter, field))
                if filter.trim().eq_ignore_ascii_case("cloze") =>
            {
                (field.trim().to_owned(), vec![String::from("cloze")])
            }
            _ => {
                let mut parts = raw.split(':');
                let first = parts.next().unwrap_or("").trim().to_owned();
                (first, parts.map(str::trim).map(str::to_owned).collect())
            }
        };
        push_node(&mut stack, &mut roots, TemplateNode::Field { key, filters });
    }
    if let Some(rest) = template.get(cursor..)
        && !rest.is_empty()
    {
        push_node(&mut stack, &mut roots, TemplateNode::Text(rest.to_owned()));
    }
    while let Some((key, negated, children)) = stack.pop() {
        push_node(
            &mut stack,
            &mut roots,
            conditional_node(key, negated, children),
        );
    }
    roots
}

fn push_node(
    stack: &mut [(String, bool, Vec<TemplateNode>)],
    roots: &mut Vec<TemplateNode>,
    node: TemplateNode,
) {
    if let Some((_, _, children)) = stack.last_mut() {
        children.push(node);
    } else {
        roots.push(node);
    }
}

fn conditional_node(
    key: String,
    negated: bool,
    children: Vec<TemplateNode>,
) -> TemplateNode {
    TemplateNode::Conditional {
        key,
        negated,
        children,
    }
}

/// Field names and values, parallel slices straight from the note.
#[derive(Clone, Copy, Debug)]
pub struct FieldValues<'a> {
    pub names: &'a [String],
    pub values: &'a [String],
}

impl<'a> FieldValues<'a> {
    #[must_use]
    pub const fn new(names: &'a [String], values: &'a [String]) -> Self {
        Self { names, values }
    }
}

/// Renders a template with field values, conditionals, and `FrontSide` support.
#[must_use]
pub fn render_template(
    template: &str,
    fields: FieldValues<'_>,
    front_side: &str,
) -> String {
    render_nodes(&parsed_template(template), fields, front_side)
}

const TEMPLATE_CACHE_LIMIT: usize = 128;

thread_local! {
    static TEMPLATES: RefCell<HashMap<String, Rc<[TemplateNode]>>> =
        RefCell::new(HashMap::new());
}

fn parsed_template(source: &str) -> Rc<[TemplateNode]> {
    TEMPLATES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(nodes) = cache.get(source) {
            return Rc::clone(nodes);
        }
        let nodes = Rc::from(parse_template(source));
        if cache.len() >= TEMPLATE_CACHE_LIMIT {
            cache.clear();
        }
        let _ = cache.insert(source.to_owned(), Rc::clone(&nodes));
        nodes
    })
}

fn render_nodes(
    nodes: &[TemplateNode],
    fields: FieldValues<'_>,
    front_side: &str,
) -> String {
    let mut output = String::new();
    for node in nodes {
        match node {
            TemplateNode::Text(text) => output.push_str(text),
            TemplateNode::Field { key, .. } => {
                if key.eq_ignore_ascii_case("FrontSide") {
                    output.push_str(front_side);
                } else if let Some(field) = key.strip_prefix("cloze:") {
                    if let Some(value) = find_field(fields, field) {
                        output.push_str(value);
                    }
                } else if let Some(value) = find_field(fields, key) {
                    output.push_str(value);
                }
            }
            TemplateNode::Conditional {
                key,
                negated,
                children,
            } => {
                let value = find_field(fields, key).unwrap_or("");
                let present = !value.trim().is_empty() && !is_empty_html(value);
                if present != *negated {
                    output
                        .push_str(&render_nodes(children, fields, front_side));
                }
            }
        }
    }
    output
}

fn find_field<'a>(fields: FieldValues<'a>, key: &str) -> Option<&'a str> {
    fields
        .names
        .iter()
        .zip(fields.values.iter())
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value.as_str())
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
    let Some(rendered_source) = template_output(model, note, ordinal, side)
    else {
        return Rendered {
            text: String::from("This note has no template."),
            side,
            ..Rendered::default()
        };
    };
    let mut preparer = math::MathPreparer::default();
    let (text, runs, blocks) = content(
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
        side,
        text_size: 0.0,
    }
}

fn template_output(
    model: &NoteModel,
    note: &Note,
    ordinal: u16,
    side: Side,
) -> Option<String> {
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
        render_template(&question, fields, "")
    } else {
        String::new()
    };
    Some(render_template(&source, fields, &front))
}

fn content(
    rendered_source: &str,
    cloze: bool,
    ordinal: u16,
    side: Side,
    mut preparer: Option<&mut math::MathPreparer>,
) -> (String, Vec<TextRun>, Vec<CardBlock>) {
    let styled = styled_text(rendered_source);
    let source_text = styled
        .iter()
        .map(|run| run.text.as_str())
        .collect::<String>();
    let runs = if cloze {
        let spans = markup::cloze_spans(&source_text, ordinal, side);
        cloze_runs(&styled, &spans)
    } else {
        styled
    };
    let runs = apply_math(normalize_runs(runs), preparer.as_deref_mut());
    let mut blocks = if cloze {
        let markup = cloze_segments(rendered_source, ordinal, side)
            .into_iter()
            .map(|segment| segment.text)
            .collect::<String>();
        card_blocks(&markup)
    } else {
        card_blocks(rendered_source)
    };
    prepare_blocks(&mut blocks, preparer);
    let text = if blocks.is_empty() {
        runs.iter().map(|run| run.text.as_str()).collect::<String>()
    } else {
        normalize_newlines(&blocks_text(&blocks))
    };
    (text, runs, blocks)
}

/// Applies cloze labels to styled runs without losing their colors.
fn cloze_runs(styled: &[TextRun], spans: &[markup::ClozeSpan]) -> Vec<TextRun> {
    let map = RunMap::new(styled);
    let mut result = Vec::new();
    let mut cursor = 0usize;
    for span in spans {
        if span.start > cursor {
            map.push_slice(cursor, span.start, &mut result);
        }
        if span.label_start < span.label_end {
            map.push_mapped_slice(
                span.label_start..span.label_end,
                &span.segment.text,
                &mut result,
            );
        } else if let Some(run) = map.style_at(span.start, span.end) {
            result.push(TextRun {
                text: span.segment.text.clone(),
                foreground: run.foreground,
                background: run.background,
                math: false,
                ..Default::default()
            });
        }
        cursor = cursor.max(span.end);
    }
    map.push_slice(cursor, map.end(), &mut result);
    result
}

/// Byte offsets of each styled run inside the rendered source text.
struct RunMap<'a> {
    runs: &'a [TextRun],
    bounds: Vec<(usize, usize, usize)>,
}

impl<'a> RunMap<'a> {
    fn new(runs: &'a [TextRun]) -> Self {
        let mut bounds = Vec::new();
        let mut cursor = 0usize;
        for (index, run) in runs.iter().enumerate() {
            let end = cursor.saturating_add(run.text.len());
            bounds.push((cursor, end, index));
            cursor = end;
        }
        Self { runs, bounds }
    }

    fn end(&self) -> usize {
        self.bounds.last().map_or(0, |(_, end, _)| *end)
    }

    fn style_at(&self, start: usize, end: usize) -> Option<&'a TextRun> {
        let (_, _, index) = self
            .bounds
            .iter()
            .find(|(from, to, _)| *from < end && *to > start)?;
        self.runs.get(*index)
    }

    fn styled_run(text: &str, source: &TextRun) -> TextRun {
        TextRun {
            text: text.to_owned(),
            foreground: source.foreground,
            background: source.background,
            math: false,
            ..Default::default()
        }
    }

    fn push_slice(&self, start: usize, end: usize, output: &mut Vec<TextRun>) {
        for &(from, to, index) in &self.bounds {
            if to <= start || from >= end {
                continue;
            }
            let Some(run) = self.runs.get(index) else {
                continue;
            };
            let from_offset = from.max(start).saturating_sub(from);
            let to_offset = to.min(end).saturating_sub(from);
            if let Some(text) = run.text.get(from_offset..to_offset)
                && !text.is_empty()
            {
                output.push(Self::styled_run(text, run));
            }
        }
    }

    fn push_mapped_slice(
        &self,
        range: std::ops::Range<usize>,
        label: &str,
        output: &mut Vec<TextRun>,
    ) {
        for &(from, to, index) in &self.bounds {
            let start = from.max(range.start);
            let end = to.min(range.end);
            if start >= end {
                continue;
            }
            let Some(run) = self.runs.get(index) else {
                continue;
            };
            let label_from = start.saturating_sub(range.start);
            let label_to = end.saturating_sub(range.start);
            if let Some(text) = label.get(label_from..label_to)
                && !text.is_empty()
            {
                output.push(Self::styled_run(text, run));
            }
        }
    }
}

/// Drops blank lines and merges adjacent runs with the same style.
fn normalize_runs(runs: Vec<TextRun>) -> Vec<TextRun> {
    let lines = split_lines(&runs);
    let mut output = Vec::new();
    for line in lines {
        if !line.iter().any(|run| !run.text.trim().is_empty()) {
            continue;
        }
        if !output.is_empty() {
            output.push(TextRun {
                text: String::from("\n"),
                ..Default::default()
            });
        }
        output.extend(line);
    }
    output
}

/// Splits math delimiters into runs that keep the raw TeX for typesetting.
fn apply_math(
    runs: Vec<TextRun>,
    mut preparer: Option<&mut math::MathPreparer>,
) -> Vec<TextRun> {
    let mut output: Vec<TextRun> = Vec::new();
    for run in runs {
        for segment in math_segments(&run.text) {
            let is_math = segment.kind != MathKind::Text;
            if is_math
                && !segment.source.is_empty()
                && let Some(preparer) = preparer.as_deref_mut()
            {
                preparer.prepare(&segment.source, segment.kind);
            }
            if let Some(last) = output.last_mut()
                && last.math == is_math
                && last.source == segment.source
                && last.kind == segment.kind
                && last.foreground == run.foreground
                && last.background == run.background
            {
                last.text.push_str(&segment.text);
            } else {
                output.push(TextRun {
                    text: segment.text,
                    foreground: run.foreground,
                    background: run.background,
                    source: segment.source,
                    kind: segment.kind,
                    math: is_math,
                    code: false,
                });
            }
        }
    }
    output
}

/// Prepares math inside text blocks before any frame is drawn.
fn prepare_blocks(
    blocks: &mut [CardBlock],
    mut preparer: Option<&mut math::MathPreparer>,
) {
    for block in blocks {
        let CardBlock::Text(lines) = block else {
            continue;
        };
        for line in lines {
            let old = std::mem::take(&mut line.spans);
            for span in old {
                if span.kind == markup::TextSpanKind::Code {
                    line.spans.push(span);
                    continue;
                }
                for segment in math_segments(&span.text) {
                    let is_math = segment.kind != MathKind::Text;
                    if is_math
                        && !segment.source.is_empty()
                        && let Some(preparer) = preparer.as_deref_mut()
                    {
                        preparer.prepare(&segment.source, segment.kind);
                    }
                    line.spans.push(TextSpan {
                        text: segment.text,
                        kind: span.kind,
                        foreground: span.foreground,
                        background: span.background,
                        source: segment.source,
                        math: is_math,
                        math_kind: segment.kind,
                    });
                }
            }
        }
    }
}

fn split_lines(runs: &[TextRun]) -> Vec<Vec<TextRun>> {
    let mut lines: Vec<Vec<TextRun>> = vec![Vec::new()];
    for run in runs {
        for (index, line) in run.text.split('\n').enumerate() {
            if index > 0 {
                lines.push(Vec::new());
            }
            if line.is_empty() {
                continue;
            }
            if let Some(current) = lines.last_mut() {
                current.push(TextRun {
                    text: line.to_owned(),
                    foreground: run.foreground,
                    background: run.background,
                    source: run.source.clone(),
                    kind: run.kind,
                    math: run.math,
                    code: false,
                });
            }
        }
    }
    lines
}

fn text_lines(card: &Rendered) -> Vec<Vec<TextRun>> {
    if card.runs.is_empty() {
        return card
            .text
            .lines()
            .map(|line| {
                vec![TextRun {
                    text: line.to_owned(),
                    ..Default::default()
                }]
            })
            .collect();
    }
    split_lines(&card.runs)
}

/// Draws one prepared card body.
#[must_use]
pub fn view(
    state: &AppState,
    rendered: &Rendered,
    _cx: &mut Cx<AppState>,
) -> El {
    let colors = state.colors();
    let size = if rendered.text_size > 0.0 {
        rendered.text_size
    } else if rendered.side == Side::Question {
        48.0
    } else {
        32.0
    };
    let height = image_height(300.0);
    let media_width = (state.width
        - 2.0 * (crate::theme::PAGE_X + crate::theme::STAGE_PADDING))
        .clamp(0.0, 520.0);
    let answer = rendered.side == Side::Answer;
    let base = if answer { colors.mauve } else { colors.text };
    let mut body = col().w_full().items_center().gap(SPACE_GROUP).color(base);
    if let Some(image) = &rendered.occlusion
        && !rendered.masks.is_empty()
    {
        body = body.child(occlusion_media(
            state,
            rendered,
            image,
            colors,
            height,
            media_width,
            answer,
        ));
    }
    let rest = rendered
        .media
        .iter()
        .filter(|media| Some(*media) != rendered.occlusion.as_ref())
        .cloned()
        .collect::<Vec<_>>();
    if !rest.is_empty() {
        body =
            body.child(media_column(state, &rest, colors, height, media_width));
    }
    for part in body_parts(
        state,
        rendered,
        base,
        TextStyle::new(size, 400.0),
        f32::INFINITY,
    ) {
        body = body.child(part);
    }
    body
}

/// One element per drawn line or code block of a prepared body, without media.
///
/// Each expression shrinks as a whole when it would pass `max_width`, so it
/// stays inside the surface the body is drawn on. A code block keeps its own
/// width.
#[must_use]
pub fn body_parts(
    state: &AppState,
    rendered: &Rendered,
    base: Color,
    style: TextStyle,
    max_width: f32,
) -> Vec<El> {
    let mut parts = Vec::new();
    if rendered.blocks.is_empty() {
        for line in text_lines(rendered) {
            parts.push(runs_line(
                state,
                &line,
                &rendered.math,
                base,
                style,
                max_width,
            ));
        }
        return parts;
    }
    let colors = state.colors();
    for content in &rendered.blocks {
        match content {
            CardBlock::Text(lines) => {
                for line in lines {
                    parts.push(spans_line(
                        state,
                        &line.spans,
                        &rendered.math,
                        base,
                        style,
                        max_width,
                    ));
                }
            }
            CardBlock::Code { language, lines } => parts.push(code_block(
                language.as_deref(),
                lines,
                colors,
                style.size,
            )),
        }
    }
    parts
}

fn runs_line(
    state: &AppState,
    runs: &[TextRun],
    prepared: &math::PreparedMath,
    base: Color,
    style: TextStyle,
    max_width: f32,
) -> El {
    let styled = runs
        .iter()
        .map(|run| SpanStyle {
            text: run.text.as_str(),
            color: run.foreground.unwrap_or(base),
            background: run.background,
            source: run.source.as_str(),
            kind: run.kind,
            math: run.math,
            code: run.code,
        })
        .collect::<Vec<_>>();
    styled_line(state, &styled, prepared, base, style, max_width)
}

fn spans_line(
    state: &AppState,
    spans: &[TextSpan],
    prepared: &math::PreparedMath,
    base: Color,
    style: TextStyle,
    max_width: f32,
) -> El {
    let styled = spans
        .iter()
        .map(|span| SpanStyle {
            text: span.text.as_str(),
            color: span.foreground.unwrap_or(base),
            background: span.background,
            source: span.source.as_str(),
            kind: span.math_kind,
            math: span.math,
            code: span.kind == markup::TextSpanKind::Code,
        })
        .collect::<Vec<_>>();
    styled_line(state, &styled, prepared, base, style, max_width)
}

/// Draws one note field with the same markup and math pipeline as a card body,
/// keeping every expression inside `max_width`.
#[must_use]
pub fn field_view(
    state: &AppState,
    source: &str,
    key: String,
    style: TextStyle,
    base: Color,
    max_width: f32,
) -> El {
    let mut preparer = math::MathPreparer::default();
    let mut blocks = card_blocks(source);
    prepare_blocks(&mut blocks, Some(&mut preparer));
    let typeset = preparer.finish();
    let colors = state.colors();
    let mut body = col().w_full();
    let mut text_key = Some(key.clone());
    let mut math_index = 0usize;

    for block in blocks {
        match block {
            CardBlock::Text(lines) => {
                for line in lines {
                    let has_math = line
                        .spans
                        .iter()
                        .any(|span| span.math && !span.source.is_empty());
                    let mut line_el = row().w_full().flex_wrap();
                    let mut content = String::new();
                    let mut ranges = Vec::new();
                    for span in line.spans {
                        let styled = SpanStyle {
                            text: span.text.as_str(),
                            color: span.foreground.unwrap_or(base),
                            background: span.background,
                            source: span.source.as_str(),
                            kind: span.math_kind,
                            math: span.math,
                            code: span.kind == markup::TextSpanKind::Code,
                        };
                        if styled.math && !styled.source.is_empty() {
                            if !content.is_empty() {
                                line_el = line_el.child(field_text(
                                    &content,
                                    &ranges,
                                    style,
                                    base,
                                    has_math,
                                    &mut text_key,
                                ));
                                content.clear();
                                ranges.clear();
                            }
                            line_el = line_el.child(
                                math::fitted_element(
                                    state.images.as_ref(),
                                    &typeset,
                                    styled.source,
                                    styled.kind,
                                    styled.color,
                                    style.size,
                                    max_width,
                                )
                                .key(format!("{key}-math-{math_index}")),
                            );
                            math_index = math_index.saturating_add(1);
                        } else {
                            push_span_range(&mut content, &mut ranges, &styled);
                        }
                    }
                    if !content.is_empty() {
                        line_el = line_el.child(field_text(
                            &content,
                            &ranges,
                            style,
                            base,
                            has_math,
                            &mut text_key,
                        ));
                    }
                    body = body.child(line_el);
                }
            }
            CardBlock::Code { language, lines } => {
                body = body.child(code_block(
                    language.as_deref(),
                    &lines,
                    colors,
                    style.size,
                ));
            }
        }
    }
    if let Some(key) = text_key {
        body = body.key(key);
    }
    body
}

fn field_text(
    content: &str,
    ranges: &[Span],
    style: TextStyle,
    base: Color,
    inline_math: bool,
    key: &mut Option<String>,
) -> El {
    let mut el = rich(content.to_owned(), ranges.to_vec())
        .font(style)
        .color(base)
        .wrap();
    el = if inline_math {
        el.shrink()
    } else {
        el.w_full()
    };
    if let Some(value) = key.take() {
        el = el.key(value);
    }
    el
}

struct SpanStyle<'a> {
    text: &'a str,
    color: Color,
    background: Option<Color>,
    source: &'a str,
    kind: MathKind,
    math: bool,
    code: bool,
}

/// Builds one centered line, grouping plain spans into one rich text element.
fn styled_line(
    state: &AppState,
    spans: &[SpanStyle<'_>],
    prepared: &math::PreparedMath,
    base: Color,
    style: TextStyle,
    max_width: f32,
) -> El {
    if !spans
        .iter()
        .any(|span| span.math && !span.source.is_empty())
    {
        let (content, ranges) = plain_ranges(spans);
        if content.is_empty() {
            return row().w_full();
        }
        return rich(content, ranges)
            .font(style)
            .color(base)
            .wrap_anywhere()
            .w_full()
            .align(rune::Align::Center);
    }
    let mut line = row().w_full().flex_wrap().center().gap(0.0);
    let mut content = String::new();
    let mut ranges: Vec<Span> = Vec::new();
    for span in spans {
        if span.math && !span.source.is_empty() {
            if !content.is_empty() {
                line = line.child(rich_text(&content, &ranges, style, base));
                content.clear();
                ranges.clear();
            }
            line = line.child(math::fitted_element(
                state.images.as_ref(),
                prepared,
                span.source,
                span.kind,
                span.color,
                style.size,
                max_width,
            ));
            continue;
        }
        push_span_range(&mut content, &mut ranges, span);
    }
    if !content.is_empty() {
        line = line.child(rich_text(&content, &ranges, style, base));
    }

    line
}

fn push_span_range(
    content: &mut String,
    ranges: &mut Vec<Span>,
    span: &SpanStyle<'_>,
) {
    let start = content.len();
    content.push_str(span.text);
    let end = content.len();
    if start == end {
        return;
    }
    let mut range = Span::new(start, end).color(span.color);
    if span.code {
        range = range.mono();
    }
    if span.math {
        range = range.italic();
    }
    if let Some(background) = span.background {
        range = range.bg(background, 2.0);
    }
    ranges.push(range);
}

fn plain_ranges(spans: &[SpanStyle<'_>]) -> (String, Vec<Span>) {
    let mut content = String::new();
    let mut ranges = Vec::new();
    for span in spans {
        push_span_range(&mut content, &mut ranges, span);
    }
    (content, ranges)
}

fn rich_text(
    content: &str,
    ranges: &[Span],
    style: TextStyle,
    base: Color,
) -> El {
    rich(content.to_owned(), ranges.to_vec())
        .font(style)
        .color(base)
        .wrap_anywhere()
        .shrink()
        .align(rune::Align::Center)
}

fn code_block(
    language: Option<&str>,
    lines: &[Vec<CodeSpan>],
    colors: Palette,
    size: f32,
) -> El {
    let code_size = (size * 0.68).clamp(13.0, 24.0);
    let background = if srgb_encode(colors.base.r) > 0.5 {
        colors.mantle
    } else {
        colors.crust
    };
    let font = TextStyle::new(code_size, 400.0).mono();
    let mut block = col()
        .w_full()
        .gap(2.0)
        .padding(SPACE_GROUP)
        .radius(10.0)
        .fill(background)
        .border(1.0, colors.surface1);
    if let Some(language) = language.filter(|value| !value.is_empty()) {
        block = block.child(
            text(language.to_owned())
                .font(TextStyle::new(10.0, 400.0))
                .color(colors.overlay),
        );
    }
    for line in lines {
        let mut content = String::new();
        let mut ranges = Vec::new();
        for span in line {
            let start = content.len();
            content.push_str(&span.text);
            let end = content.len();
            if start != end {
                ranges.push(
                    Span::new(start, end).color(token_color(span.kind, colors)),
                );
            }
        }
        if content.is_empty() {
            content.push(' ');
        }
        block = block.child(rich(content, ranges).font(font).nowrap());
    }
    block
}

fn token_color(kind: TokenKind, colors: Palette) -> Color {
    match kind {
        TokenKind::Plain => colors.text,
        TokenKind::Comment => colors.overlay,
        TokenKind::Keyword => colors.mauve,
        TokenKind::Type => colors.blue,
        TokenKind::Function => colors.teal,
        TokenKind::String => colors.green,
        TokenKind::Number => colors.peach,
        TokenKind::Operator => colors.red,
        TokenKind::Punctuation => colors.subtext,
    }
}

/// Resolves a media name inside the collection media directory.
///
/// Names come from imported card content, so absolute paths and parent
/// segments are rejected instead of escaping `media_dir`.
#[must_use]
pub fn media_path(media_dir: &Path, name: &str) -> Option<PathBuf> {
    let path = Path::new(name);
    let mut components = path.components();
    let single = matches!(components.next(), Some(Component::Normal(_)))
        && components.next().is_none();
    single.then(|| media_dir.join(path))
}

fn media_image(
    images: Option<&rune::ImageCache>,
    media_dir: &Path,
    name: &str,
    height: f32,
    max_width: f32,
    colors: Palette,
) -> El {
    let Some(path) = media_path(media_dir, name) else {
        return unavailable_media(colors, height);
    };
    let Some(images) = images else {
        return unavailable_media(colors, height);
    };
    // Pending images paint nothing and the decode wake repaints them, so the
    // pixels handle is attached before it resolves.
    let pixels = images.file(path, height, 1.0).pixels().clone();
    el().w(max_width.clamp(0.0, 520.0))
        .h(height)
        .pixels_fit(&pixels, SurfaceFit::Fit)
}

fn unavailable_media(colors: Palette, height: f32) -> El {
    text("Media unavailable")
        .font(TextStyle::new(12.0, 400.0))
        .color(colors.subtext)
        .h(height)
        .center()
}

/// Renders field value media into a column of images and sound captions.
#[must_use]
pub fn media_column(
    state: &AppState,
    refs: &[MediaRef],
    colors: Palette,
    height: f32,
    max_width: f32,
) -> El {
    let mut column = col().items_center().gap(SPACE_GROUP);
    for media in refs {
        column = column.child(match media.kind {
            MediaKind::Image => media_image(
                state.images.as_ref(),
                &state.options.paths.media_dir,
                &media.name,
                height,
                max_width,
                colors,
            ),
            MediaKind::Sound => row()
                .items_center()
                .gap(SPACE_GROUP)
                .child(
                    text("[sound]")
                        .font(TextStyle::new(12.0, 400.0))
                        .color(colors.subtext),
                )
                .child(
                    text(media.name.clone())
                        .font(TextStyle::new(12.0, 400.0))
                        .color(colors.mauve),
                ),
        });
    }
    column
}

fn occlusion_media(
    state: &AppState,
    rendered: &Rendered,
    image: &MediaRef,
    colors: Palette,
    height: f32,
    max_width: f32,
    answer: bool,
) -> El {
    let media_dir = &state.options.paths.media_dir;
    let path = media_path(media_dir, &image.name);
    let loaded = state.images.as_ref().zip(path).map(|(images, path)| {
        (
            images.file(path, height, 1.0),
            state.options.paths.media_dir.clone(),
        )
    });
    let natural = rendered.occlusion_size.or_else(|| {
        loaded
            .as_ref()
            .and_then(|(image, _)| image.size())
            .map(|[w, h]| {
                (
                    f32::from(u16::try_from(w).unwrap_or(u16::MAX)),
                    f32::from(u16::try_from(h).unwrap_or(u16::MAX)),
                )
            })
    });
    let (width, fitted) =
        natural.map_or((max_width, height), |(natural_w, natural_h)| {
            let natural_w = natural_w.max(1.0);
            let natural_h = natural_h.max(1.0);
            let scale = (max_width / natural_w).min(height / natural_h);
            (natural_w * scale, natural_h * scale)
        });
    let picture = loaded
        .as_ref()
        .map(|(image, _)| {
            el().w(width)
                .h(fitted)
                .pixels_fit(image.pixels(), SurfaceFit::Fit)
        })
        .unwrap_or_else(|| el().w(width).h(fitted).fill(colors.surface0));
    el().w(width)
        .h(fitted)
        .child(picture)
        .child(occlusion_layer(
            &rendered.masks,
            colors,
            answer,
            width,
            fitted,
        ))
}

/// Occlusion shapes over an image, in image-relative coordinates.
#[must_use]
pub fn occlusion_layer(
    masks: &[MaskOverlay],
    colors: Palette,
    answer: bool,
    width: f32,
    height: f32,
) -> El {
    let mut layer = el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    for mask in masks {
        let fill = if answer {
            alpha(colors.red, 0.10)
        } else if mask.active || mask.occlude_inactive {
            alpha(colors.red, 0.72)
        } else {
            continue;
        };
        let border = if answer {
            alpha(colors.red, 0.7)
        } else {
            colors.crust
        };
        if mask.shape == ShapeKind::Polygon && !mask.points.is_empty() {
            let points = mask
                .points
                .iter()
                .map(|(x, y)| [*x * width, *y * height])
                .collect::<Vec<_>>();
            let shape = Shape::new().fill(points.clone(), fill).stroke_with(
                points,
                true,
                1.0,
                LineCap::Butt,
                border,
            );
            layer = layer.child(canvas_with(move |_, _| shape.clone()).pin(
                Some(0.0),
                Some(0.0),
                Some(0.0),
                Some(0.0),
            ));
            continue;
        }
        let mut shape = el()
            .absolute(mask.left * width, mask.top * height)
            .size(mask.width * width, mask.height * height)
            .fill(fill)
            .border(1.0, border);
        if mask.shape == ShapeKind::Ellipse {
            shape = shape.radius(10_000.0);
        } else if mask.shape == ShapeKind::Text {
            shape = shape.radius(4.0);
            if answer && let Some(label) = mask.text.as_ref() {
                shape = shape.child(
                    text(label.clone())
                        .font(TextStyle::new(14.0, 400.0))
                        .color(colors.text)
                        .center(),
                );
            }
        } else {
            shape = shape.radius(3.0);
        }
        layer = layer.child(shape);
    }
    layer
}

/// Line height as a multiple of the font size.
const LINE_HEIGHT: f32 = 1.25;

#[expect(
    clippy::cast_precision_loss,
    reason = "a card never carries more characters than f32 holds exactly"
)]
fn glyph_count(card: &Rendered) -> f32 {
    card.text.chars().count() as f32
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a card never carries more lines than f32 holds exactly"
)]
fn line_count(card: &Rendered) -> f32 {
    card.text.lines().count() as f32
}

/// Largest text size whose wrapped lines still fit a stage area.
fn fit_size(characters: f32, available: f32, width: f32) -> f32 {
    if characters <= 0.0 {
        return f32::INFINITY;
    }
    // Wrapped height grows with the square of the size: height = characters *
    // 0.62 * 1.25 * size^2 / width, so the fitting size is the square root.
    (available * width / (0.775 * characters)).max(0.0).sqrt()
}

/// Smallest card text size. Longer bodies scroll instead of shrinking below it.
pub const MIN_STAGE_TEXT_SIZE: f32 = 16.0;

/// Sizes question and answer text for one review stage frame.
///
/// Both halves share one budget when the answer shows, so a long question and a
/// long answer shrink together instead of each claiming the whole stage.
#[must_use]
pub fn stage_text_sizes(
    question: Option<&Rendered>,
    answer: Option<&Rendered>,
    stage_height: f32,
    stage_width: f32,
    answer_visible: bool,
) -> (f32, Option<f32>) {
    let media = |card: &Rendered| {
        !card.media.is_empty()
            || !card.masks.is_empty()
            || card.occlusion.is_some()
    };
    let characters = |card: Option<&Rendered>| card.map_or(0.0, glyph_count);
    let lines = |card: Option<&Rendered>| card.map_or(0.0, line_count);
    let question_chars = characters(question);
    let answer_chars = characters(answer);
    let with_media = question.is_some_and(media)
        || (answer_visible && answer.is_some_and(media));
    // Showing both halves spends part of the stage on the separator and gaps.
    let available = stage_height
        * if with_media {
            0.42
        } else if answer_visible {
            0.52
        } else {
            0.68
        };
    let width = (stage_width - 2.0 * crate::theme::STAGE_PADDING).max(0.0);
    let shared = if answer_visible {
        question_chars + answer_chars
    } else {
        question_chars
    };
    let shared_lines = if answer_visible {
        lines(question) + lines(answer)
    } else {
        lines(question)
    };
    // A hard line break costs a full line whatever the glyph count says. Lines
    // that also wrap can overshoot by one line each; the panel clip takes that.
    let by_lines = if shared_lines > 0.0 {
        available / (LINE_HEIGHT * shared_lines)
    } else {
        f32::INFINITY
    };
    let fitted = fit_size(shared, available, width).min(by_lines);
    let question_size = fitted.clamp(
        MIN_STAGE_TEXT_SIZE,
        if answer_visible { 40.0 } else { 84.0 },
    );
    let answer_size =
        answer_visible.then(|| fitted.clamp(MIN_STAGE_TEXT_SIZE, 32.0));
    (question_size, answer_size)
}

/// Media height inside a review stage.
#[must_use]
pub const fn image_height(stage_height: f32) -> f32 {
    (stage_height * 0.38).clamp(96.0, 180.0)
}

#[cfg(test)]
mod tests {
    use std::{fmt::Write as _, path::Path, sync::Arc};

    use ranki_model::{Card, CardTemplate, Note, NoteKind};
    use rune::{Color, ImageCache};

    use super::{
        Cache, CardBlock, FieldValues, MathKind, MediaKind, MediaRef, Rendered,
        Side, build, card_blocks, math, render, render_template,
        stage_text_sizes,
    };

    fn model(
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

    fn note(fields: &[&str]) -> Note {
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

    fn card(ordinal: u16) -> Card {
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
                32.0,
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
                32.0,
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

    #[test]
    fn conditionals_hide_empty_fields() {
        let model = model(
            &["Front", "Add Reverse", "Back"],
            "{{Front}}{{#Add Reverse}} + {{Back}}{{/Add Reverse}}",
            "{{Front}}",
            false,
        );
        let text = render_template(
            "{{Front}}{{#Add Reverse}} + {{Back}}{{/Add Reverse}}",
            FieldValues::new(
                &model.fields,
                &["One".to_owned(), String::new(), "Two".to_owned()],
            ),
            "",
        );
        assert_eq!(text, "One");
        let text = render_template(
            "{{Front}}{{#Add Reverse}} + {{Back}}{{/Add Reverse}}",
            FieldValues::new(
                &model.fields,
                &["One".to_owned(), "yes".to_owned(), "Two".to_owned()],
            ),
            "",
        );
        assert_eq!(text, "One + Two");
        let _ = card_blocks("plain");
    }

    fn body(text: &str, image: bool) -> Rendered {
        Rendered {
            text: text.to_owned(),
            media: if image {
                vec![MediaRef {
                    kind: MediaKind::Image,
                    name: String::from("flag.png"),
                }]
            } else {
                Vec::new()
            },
            ..Rendered::default()
        }
    }

    #[test]
    fn longer_card_text_never_gets_a_larger_size() {
        let long = "x".repeat(2000);
        let short = body("x", false);
        let medium = body(&"x".repeat(200), false);
        let long = body(&long, false);
        let (short_size, _) =
            stage_text_sizes(Some(&short), None, 490.0, 1064.0, false);
        let (medium_size, _) =
            stage_text_sizes(Some(&medium), None, 490.0, 1064.0, false);
        let (long_size, _) =
            stage_text_sizes(Some(&long), None, 490.0, 1064.0, false);
        assert!(short_size > medium_size);
        assert!(medium_size > long_size);
    }

    #[test]
    fn the_stage_caps_question_and_answer_sizes() {
        let question = body("x", false);
        let answer = body("y", false);
        let (hidden, none) =
            stage_text_sizes(Some(&question), None, 490.0, 1064.0, false);
        assert_eq!(hidden, 84.0);
        assert!(none.is_none());
        let (shown, revealed) = stage_text_sizes(
            Some(&question),
            Some(&answer),
            490.0,
            1064.0,
            true,
        );
        assert_eq!(shown, 40.0);
        assert_eq!(revealed, Some(32.0));
    }

    #[test]
    fn answer_media_does_not_shrink_a_hidden_question() {
        let question = body(&"x".repeat(120), false);
        let answer = body(&"y".repeat(120), true);
        let plain = body(&"y".repeat(120), false);
        let (without, _) = stage_text_sizes(
            Some(&question),
            Some(&plain),
            490.0,
            1064.0,
            false,
        );
        let (with, _) = stage_text_sizes(
            Some(&question),
            Some(&answer),
            490.0,
            1064.0,
            false,
        );
        assert_eq!(without, with);
    }

    #[test]
    fn hard_line_breaks_fit_the_stage() {
        let field = vec!["x".repeat(30); 6].join("\n");
        let question = body(&field, false);
        let answer = body(&field, false);
        let (question_size, answer_size) = stage_text_sizes(
            Some(&question),
            Some(&answer),
            490.0,
            1064.0,
            true,
        );
        let total = (question_size + answer_size.unwrap()) * 1.25 * 6.0;
        assert!(total <= 490.0 * 0.52 + 0.01, "lines take {total}");
    }

    #[test]
    fn long_card_text_stays_readable() {
        let long = body(&"x".repeat(4000), false);
        let (question, answer) =
            stage_text_sizes(Some(&long), Some(&long), 490.0, 320.0, true);
        assert_eq!(question, 16.0);
        assert_eq!(answer, Some(16.0));
        let (hidden, _) =
            stage_text_sizes(Some(&long), None, 320.0, 320.0, false);
        assert_eq!(hidden, 16.0);
    }
}
