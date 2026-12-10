//! Card text to drawable runs: cloze masking, math splitting, and lines.

use crate::card_view::{
    content::{
        CardBlock, ClozeKind, MathKind, Side, TextRun, TextSpan, TextSpanKind,
        blocks_text,
    },
    markup::{
        blocks::card_blocks,
        cloze::{ClozeSpan, cloze_segments, cloze_spans},
        inline::{normalize_newlines, styled_text},
        math_text::math_segments,
    },
    math,
};

pub(super) fn parse_content(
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
        let spans = cloze_spans(&source_text, ordinal, side);
        cloze_runs(&styled, &spans)
    } else {
        styled
    };
    let runs = apply_math(normalize_runs(runs), preparer.as_deref_mut());
    let mut blocks = if cloze {
        let markup = cloze_segments(rendered_source, ordinal, side)
            .into_iter()
            .map(|segment| {
                if matches!(
                    segment.kind,
                    ClozeKind::ActiveQuestion | ClozeKind::ActiveAnswer
                ) {
                    format!("<span class=\"cloze\">{}</span>", segment.text)
                } else {
                    segment.text
                }
            })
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
fn cloze_runs(styled: &[TextRun], spans: &[ClozeSpan]) -> Vec<TextRun> {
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
                matches!(
                    span.segment.kind,
                    ClozeKind::ActiveQuestion | ClozeKind::ActiveAnswer
                ),
                &mut result,
            );
        } else if let Some(run) = map.style_at(span.start, span.end) {
            result.push(TextRun {
                text: span.segment.text.clone(),
                foreground: run.foreground,
                background: run.background,
                math: false,
                bold: run.bold,
                italic: run.italic,
                underline: run.underline,
                strikethrough: run.strikethrough,
                cloze_active: run.cloze_active
                    || matches!(
                        span.segment.kind,
                        ClozeKind::ActiveQuestion | ClozeKind::ActiveAnswer
                    ),
                link: run.link.clone(),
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

    fn styled_run(text: &str, source: &TextRun, cloze_active: bool) -> TextRun {
        TextRun {
            text: text.to_owned(),
            foreground: source.foreground,
            background: source.background,
            math: false,
            bold: source.bold,
            italic: source.italic,
            underline: source.underline,
            strikethrough: source.strikethrough,
            cloze_active: source.cloze_active || cloze_active,
            link: source.link.clone(),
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
                output.push(Self::styled_run(text, run, false));
            }
        }
    }

    fn push_mapped_slice(
        &self,
        range: std::ops::Range<usize>,
        label: &str,
        cloze_active: bool,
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
                output.push(Self::styled_run(text, run, cloze_active));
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
                && last.link == run.link
                && last.bold == run.bold
                && last.italic == run.italic
                && last.underline == run.underline
                && last.strikethrough == run.strikethrough
                && last.cloze_active == run.cloze_active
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
                    bold: run.bold,
                    italic: run.italic,
                    underline: run.underline,
                    strikethrough: run.strikethrough,
                    cloze_active: run.cloze_active,
                    link: run.link.clone(),
                });
            }
        }
    }
    output
}

/// Prepares math inside text blocks before any frame is drawn.
pub(super) fn prepare_blocks(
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
                if span.kind == TextSpanKind::Code {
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
                        bold: span.bold,
                        italic: span.italic,
                        underline: span.underline,
                        strikethrough: span.strikethrough,
                        cloze_active: span.cloze_active,
                        link: span.link.clone(),
                    });
                }
            }
        }
    }
}

pub(super) fn split_lines(runs: &[TextRun]) -> Vec<Vec<TextRun>> {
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
                    bold: run.bold,
                    italic: run.italic,
                    underline: run.underline,
                    strikethrough: run.strikethrough,
                    cloze_active: run.cloze_active,
                    link: run.link.clone(),
                });
            }
        }
    }
    lines
}
