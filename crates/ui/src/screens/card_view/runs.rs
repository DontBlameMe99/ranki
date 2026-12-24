use std::mem;
use std::ops::Range;

use crate::card_view::{
    content::{
        CardBlock, CardLine, ClozeKind, ClozeSegment, MathKind, MathSegment,
        Side, TextEffects, TextRun, TextSpan, TextSpanKind, blocks_text,
    },
    markup::{
        blocks::card_blocks,
        cloze::{ClozeSpan, cloze_segments, cloze_spans},
        inline::{normalize_newlines, styled_text},
        math_text::math_segments,
    },
    math,
};

pub(super) struct ContentParser<'a> {
    source: &'a str,
    cloze: bool,
    ordinal: u16,
    side: Side,
}

impl<'a> ContentParser<'a> {
    pub(super) const fn new(source: &'a str) -> Self {
        Self {
            source,
            cloze: false,
            ordinal: 0,
            side: Side::Question,
        }
    }

    pub(super) const fn cloze(mut self, cloze: bool) -> Self {
        self.cloze = cloze;
        self
    }

    pub(super) const fn page(mut self, ordinal: u16, side: Side) -> Self {
        self.ordinal = ordinal;
        self.side = side;
        self
    }

    pub(super) fn parse(
        self,
        mut preparer: Option<&mut math::MathPreparer>,
    ) -> (String, Vec<TextRun>, Vec<CardBlock>) {
        let styled = styled_text(self.source);
        let source_text = styled
            .iter()
            .map(|run| run.text.as_str())
            .collect::<String>();
        let initial_runs = if self.cloze {
            let spans = cloze_spans(&source_text, self.ordinal, self.side);
            cloze_runs(&styled, &spans)
        } else {
            styled
        };
        let runs =
            apply_math(normalize_runs(&initial_runs), preparer.as_deref_mut());
        let mut blocks = if self.cloze {
            let markup = cloze_segments(self.source, self.ordinal, self.side)
                .into_iter()
                .map(cloze_markup)
                .collect::<String>();
            card_blocks(&markup)
        } else {
            card_blocks(self.source)
        };
        prepare_blocks(&mut blocks, preparer);
        let text = if blocks.is_empty() {
            runs.iter().map(|run| run.text.as_str()).collect::<String>()
        } else {
            normalize_newlines(&blocks_text(&blocks))
        };
        (text, runs, blocks)
    }
}

fn cloze_markup(segment: ClozeSegment) -> String {
    if cloze_active(segment.kind) {
        format!("<span class=\"cloze\">{}</span>", segment.text)
    } else {
        segment.text
    }
}

const fn cloze_active(kind: ClozeKind) -> bool {
    matches!(kind, ClozeKind::ActiveQuestion | ClozeKind::ActiveAnswer)
}

const fn cloze_effects(
    mut effects: TextEffects,
    kind: ClozeKind,
) -> TextEffects {
    if cloze_active(kind) {
        effects.cloze = true;
    }
    effects
}

fn cloze_runs(styled: &[TextRun], spans: &[ClozeSpan]) -> Vec<TextRun> {
    let map = RunMap::new(styled);
    let mut result = Vec::new();
    let mut cursor = 0usize;
    for span in spans {
        if span.start > cursor {
            map.push_slice(cursor..span.start, &mut result);
        }
        if span.label_start < span.label_end {
            map.push_label(span, &mut result);
        } else if let Some(run) = map.style_at(span.start, span.end) {
            result.push(TextRun {
                text: span.segment.text.clone(),
                foreground: run.foreground,
                background: run.background,
                effects: cloze_effects(run.effects, span.segment.kind),
                link: run.link.clone(),
                ..Default::default()
            });
        }
        cursor = cursor.max(span.end);
    }
    map.push_slice(cursor..map.end(), &mut result);
    result
}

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

    fn styled_run(text: &str, source: &TextRun, active: bool) -> TextRun {
        let mut effects = source.effects;
        effects.cloze = active;
        TextRun {
            text: text.to_owned(),
            foreground: source.foreground,
            background: source.background,
            effects,
            link: source.link.clone(),
            ..Default::default()
        }
    }

    fn push_slice(&self, range: Range<usize>, output: &mut Vec<TextRun>) {
        output.extend(
            self.bounds
                .iter()
                .copied()
                .filter_map(|bound| self.slice_piece(bound, &range)),
        );
    }

    fn slice_piece(
        &self,
        bound: (usize, usize, usize),
        range: &Range<usize>,
    ) -> Option<TextRun> {
        let (from, to, index) = bound;
        if to <= range.start || from >= range.end {
            return None;
        }
        let run = self.runs.get(index)?;
        let from_offset = from.max(range.start).saturating_sub(from);
        let to_offset = to.min(range.end).saturating_sub(from);
        let text = run.text.get(from_offset..to_offset)?;
        (!text.is_empty()).then(|| Self::styled_run(text, run, false))
    }

    fn push_label(&self, span: &ClozeSpan, output: &mut Vec<TextRun>) {
        output.extend(
            self.bounds
                .iter()
                .copied()
                .filter_map(|bound| self.label_piece(bound, span)),
        );
    }

    fn label_piece(
        &self,
        bound: (usize, usize, usize),
        span: &ClozeSpan,
    ) -> Option<TextRun> {
        let (from, to, index) = bound;
        let range = span.label_start..span.label_end;
        let start = from.max(range.start);
        let end = to.min(range.end);
        if start >= end {
            return None;
        }
        let run = self.runs.get(index)?;
        let label_from = start.saturating_sub(range.start);
        let label_to = end.saturating_sub(range.start);
        let text = span.segment.text.get(label_from..label_to)?;
        (!text.is_empty()).then(|| {
            Self::styled_run(text, run, cloze_active(span.segment.kind))
        })
    }
}

fn normalize_runs(runs: &[TextRun]) -> Vec<TextRun> {
    let lines = split_lines(runs);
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

fn apply_math(
    runs: Vec<TextRun>,
    preparer: Option<&mut math::MathPreparer>,
) -> Vec<TextRun> {
    let mut builder = MathRunBuilder::new(preparer);
    for run in runs {
        for segment in math_segments(&run.text) {
            builder.push(&run, segment);
        }
    }
    builder.finish()
}

struct MathRunBuilder<'a> {
    output: Vec<TextRun>,
    preparer: Option<&'a mut math::MathPreparer>,
}

impl<'a> MathRunBuilder<'a> {
    const fn new(preparer: Option<&'a mut math::MathPreparer>) -> Self {
        Self {
            output: Vec::new(),
            preparer,
        }
    }

    fn push(&mut self, run: &TextRun, segment: MathSegment) {
        let is_math = segment.kind != MathKind::Text;
        if is_math
            && !segment.source.is_empty()
            && let Some(preparer) = self.preparer.as_deref_mut()
        {
            preparer.prepare(&segment.source, segment.kind);
        }
        let mut effects = run.effects;
        effects.code = false;
        let merges = self.output.last().is_some_and(|last| {
            last.is_math() == is_math
                && last.source == segment.source
                && last.kind == segment.kind
                && last.foreground == run.foreground
                && last.background == run.background
                && last.link == run.link
                && last.effects == effects
        });
        if merges && let Some(last) = self.output.last_mut() {
            last.text.push_str(&segment.text);
            return;
        }
        self.output.push(TextRun {
            text: segment.text,
            foreground: run.foreground,
            background: run.background,
            source: segment.source,
            kind: segment.kind,
            effects,
            link: run.link.clone(),
        });
    }

    fn finish(self) -> Vec<TextRun> {
        self.output
    }
}

pub(super) fn prepare_blocks(
    blocks: &mut [CardBlock],
    preparer: Option<&mut math::MathPreparer>,
) {
    let mut helper = BlockPreparer::new(preparer);
    helper.prepare(blocks);
}

struct BlockPreparer<'a> {
    preparer: Option<&'a mut math::MathPreparer>,
}

impl<'a> BlockPreparer<'a> {
    const fn new(preparer: Option<&'a mut math::MathPreparer>) -> Self {
        Self { preparer }
    }

    fn prepare(&mut self, blocks: &mut [CardBlock]) {
        for block in blocks {
            self.prepare_block(block);
        }
    }

    fn prepare_block(&mut self, block: &mut CardBlock) {
        let CardBlock::Text(lines) = block else {
            return;
        };
        for line in lines {
            self.prepare_line(line);
        }
    }

    fn prepare_line(&mut self, line: &mut CardLine) {
        let old = mem::take(&mut line.spans);
        for span in old {
            self.prepare_span(span, &mut line.spans);
        }
    }

    fn prepare_span(&mut self, span: TextSpan, output: &mut Vec<TextSpan>) {
        if span.kind == TextSpanKind::Code {
            output.push(span);
            return;
        }
        for segment in math_segments(&span.text) {
            self.prepare_math(&segment);
            output.push(TextSpan {
                text: segment.text,
                kind: span.kind,
                foreground: span.foreground,
                background: span.background,
                source: segment.source,
                math_kind: segment.kind,
                effects: span.effects,
                link: span.link.clone(),
            });
        }
    }

    fn prepare_math(&mut self, segment: &MathSegment) {
        let is_math = segment.kind != MathKind::Text;
        if is_math
            && !segment.source.is_empty()
            && let Some(preparer) = self.preparer.as_deref_mut()
        {
            preparer.prepare(&segment.source, segment.kind);
        }
    }
}

pub(super) fn split_lines(runs: &[TextRun]) -> Vec<Vec<TextRun>> {
    let mut lines: Vec<Vec<TextRun>> = vec![Vec::new()];
    for run in runs {
        append_run_lines(&mut lines, run);
    }
    lines
}

fn append_run_lines(lines: &mut Vec<Vec<TextRun>>, run: &TextRun) {
    for (index, line) in run.text.split('\n').enumerate() {
        if index > 0 {
            lines.push(Vec::new());
        }
        if line.is_empty() {
            continue;
        }
        let Some(current) = lines.last_mut() else {
            continue;
        };
        current.push(TextRun {
            text: line.to_owned(),
            foreground: run.foreground,
            background: run.background,
            source: run.source.clone(),
            kind: run.kind,
            effects: TextEffects {
                code: false,
                ..run.effects
            },
            link: run.link.clone(),
        });
    }
}
