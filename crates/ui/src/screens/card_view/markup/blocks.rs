use super::highlight::highlight_code;
use super::inline::{
    decode_entities, hidden_at, hides_element, is_void_element, styled_text,
    tag_name,
};
use crate::card_view::content::{
    CardBlock, CardLine, TextEffects, TextRun, TextSpan, TextSpanKind,
};

#[must_use]
pub fn card_blocks(input: &str) -> Vec<CardBlock> {
    let source = input;
    let mut blocks = Vec::new();
    let mut pending = String::new();
    let mut cursor = 0usize;
    while let Some(rest) = source.get(cursor..) {
        let Some((at, fenced)) = next_block_marker(source, cursor) else {
            pending.push_str(rest);
            break;
        };
        pending.push_str(rest.get(..at).unwrap_or(""));
        flush_text(&mut blocks, &pending);
        pending.clear();
        let start = cursor.saturating_add(at);
        let parsed = if fenced {
            parse_fence(source, start)
        } else {
            parse_pre(source, start)
        };
        if let Some((block, end)) = parsed {
            blocks.push(block);
            cursor = end;
        } else if fenced {
            pending.push_str("```");
            cursor = start.saturating_add(3);
        } else {
            pending.push_str("<pre");
            cursor = start.saturating_add(4);
        }
    }
    flush_text(&mut blocks, &pending);
    blocks
}
fn next_block_marker(input: &str, cursor: usize) -> Option<(usize, bool)> {
    let rest = input.get(cursor..)?;
    let mut offset = 0usize;
    while let Some(tail) = rest.get(offset..) {
        let fence = tail.find("```").map(|at| (at, ScanMarker::new(0)));
        let pre = tail.find("<pre").map(|at| (at, ScanMarker::new(1)));
        let tick = tail.find('`').map(|at| (at, ScanMarker::new(2)));
        let hidden = hidden_at(tail)
            .map(|(at, _, closing)| (at, ScanMarker::new_hidden(3, closing)));
        let code_tag = tail.find("<code").map(|at| (at, ScanMarker::new(4)));
        let display_none = display_none_at(tail)
            .map(|(at, closing)| (at, ScanMarker::new_hidden(5, &closing)));
        let (at, marker) = [fence, pre, tick, hidden, code_tag, display_none]
            .into_iter()
            .flatten()
            .min_by_key(|(at, marker)| (*at, marker.rank()))?;
        match marker.kind {
            0 => return Some((offset.saturating_add(at), true)),
            1 => return Some((offset.saturating_add(at), false)),
            2..=5 => {
                let consumed = skipped_span(tail, at, &marker)?;
                offset = offset.saturating_add(consumed);
            }
            _ => return None,
        }
    }
    None
}

struct ScanMarker {
    kind: u8,
    closing: String,
}

impl ScanMarker {
    const fn new(kind: u8) -> Self {
        Self {
            kind,
            closing: String::new(),
        }
    }

    fn new_hidden(kind: u8, closing: &str) -> Self {
        Self {
            kind,
            closing: closing.to_owned(),
        }
    }

    const fn rank(&self) -> u8 {
        if self.kind == 5 {
            0
        } else {
            self.kind.saturating_add(1)
        }
    }
}

fn skipped_span(tail: &str, at: usize, marker: &ScanMarker) -> Option<usize> {
    match marker.kind {
        2 => {
            let after = tail.get(at.saturating_add(1)..)?;
            let end = after.find('`')?;
            Some(at.saturating_add(1).saturating_add(end).saturating_add(1))
        }
        4 => {
            let open_len = "<code".len();
            let after = tail.get(at.saturating_add(open_len)..)?;
            let end = after.find("</code>")?;
            Some(
                at.saturating_add(open_len)
                    .saturating_add(end)
                    .saturating_add("</code>".len()),
            )
        }
        3 | 5 => {
            let end = hidden_end(tail, at, &marker.closing)?;
            Some(at.saturating_add(end).saturating_add(marker.closing.len()))
        }
        _ => None,
    }
}

fn hidden_end(tail: &str, at: usize, closing: &str) -> Option<usize> {
    let name = closing.trim_start_matches("</").trim_end_matches('>');
    let mut depth = 0usize;
    let mut cursor = at;
    while let Some(rest) = tail.get(cursor..) {
        let start = cursor.saturating_add(rest.find('<')?);
        let tag_end = tail
            .get(start..)?
            .find('>')
            .map(|end| start.saturating_add(end).saturating_add(1))?;
        let tag = tail.get(start..tag_end)?;
        let lower = tag.to_ascii_lowercase();
        let (tag_name, is_close) = tag_name(&lower);
        if tag_name != name || tag.ends_with("/>") {
            cursor = tag_end;
            continue;
        }
        if !is_close {
            depth = depth.saturating_add(1);
            cursor = tag_end;
            continue;
        }
        depth = depth.saturating_sub(1);
        if depth == 0 {
            return Some(start.saturating_sub(at));
        }
        cursor = tag_end;
    }
    None
}

fn display_none_at(tail: &str) -> Option<(usize, String)> {
    let mut offset = 0usize;
    while let Some(rest) = tail.get(offset..) {
        let start = offset.saturating_add(rest.find('<')?);
        let tag_end = tail
            .get(start..)?
            .find('>')
            .map(|end| start.saturating_add(end).saturating_add(1))?;
        let tag = tail.get(start..tag_end)?;
        let lower = tag.to_ascii_lowercase();
        let (name, closing) = tag_name(&lower);
        if !closing
            && !tag.ends_with("/>")
            && !is_void_element(name)
            && hides_element(tag, &lower)
        {
            return Some((start, format!("</{name}>")));
        }
        offset = tag_end;
    }
    None
}

const fn earliest(
    first: Option<(usize, bool)>,
    second: Option<(usize, bool)>,
) -> Option<(usize, bool)> {
    match (first, second) {
        (Some(left), Some(right)) => {
            Some(if left.0 <= right.0 { left } else { right })
        }
        (Some(found), None) | (None, Some(found)) => Some(found),
        (None, None) => None,
    }
}

fn flush_text(blocks: &mut Vec<CardBlock>, text: &str) {
    let plain = TextFlusher::new(text).run();
    let mut lines = Vec::new();
    push_spans(&mut lines, &plain, TextSpanKind::Plain);
    if !lines.is_empty() {
        blocks.push(CardBlock::Text(lines));
    }
}

enum FlushStep {
    Continue,
    Stop,
}

struct TextFlusher<'a> {
    text: &'a str,
    plain: String,
    cursor: usize,
}

impl<'a> TextFlusher<'a> {
    const fn new(text: &'a str) -> Self {
        Self {
            text,
            plain: String::new(),
            cursor: 0,
        }
    }

    fn run(mut self) -> String {
        while self.step() {}
        self.plain
    }

    fn step(&mut self) -> bool {
        let Some(rest) = self.text.get(self.cursor..) else {
            return false;
        };
        if rest.is_empty() {
            return false;
        }
        match self.hidden_step(rest) {
            Some(FlushStep::Continue) => return true,
            Some(FlushStep::Stop) => return false,
            None => {}
        }
        if !self.take_code(rest) {
            self.plain.push_str(rest);
            return false;
        }
        true
    }

    fn hidden_step(&mut self, rest: &'a str) -> Option<FlushStep> {
        let (at, _, closing) = hidden_at(rest)?;
        let code = earliest(
            rest.find("<code").map(|at| (at, false)),
            rest.find('`').map(|at| (at, true)),
        );
        if code.is_some_and(|(code_at, _)| code_at < at) {
            return None;
        }
        self.plain.push_str(rest.get(..at).unwrap_or(""));
        let tail = rest.get(at..).unwrap_or("");
        let Some(end) = tail.find(closing) else {
            return Some(FlushStep::Stop);
        };
        self.cursor = self
            .cursor
            .saturating_add(at)
            .saturating_add(end)
            .saturating_add(closing.len());
        Some(FlushStep::Continue)
    }

    fn take_code(&mut self, rest: &'a str) -> bool {
        let code = earliest(
            rest.find("<code").map(|at| (at, false)),
            rest.find('`').map(|at| (at, true)),
        );
        let Some((at, backtick)) = code else {
            return false;
        };
        self.plain.push_str(rest.get(..at).unwrap_or(""));
        let start = self.cursor.saturating_add(at);
        if backtick {
            self.take_backtick(start);
        } else {
            self.take_code_tag(start);
        }
        true
    }

    fn take_backtick(&mut self, start: usize) {
        let after = self.text.get(start.saturating_add(1)..).unwrap_or("");
        if let Some(end) = after.find('`') {
            let slice_end = start.saturating_add(end).saturating_add(2);
            self.plain
                .push_str(self.text.get(start..slice_end).unwrap_or(""));
            self.cursor = slice_end;
        } else {
            self.plain.push('`');
            self.cursor = start.saturating_add(1);
        }
    }

    fn take_code_tag(&mut self, start: usize) {
        let after = self.text.get(start..).unwrap_or("");
        let Some(tag_end) = after.find('>') else {
            self.plain.push_str("<code");
            self.cursor = start.saturating_add(5);
            return;
        };
        let body_start = start.saturating_add(tag_end).saturating_add(1);
        let body = self.text.get(body_start..).unwrap_or("");
        if let Some(end) = body.find("</code>") {
            let code_end = body_start
                .saturating_add(end)
                .saturating_add("</code>".len());
            self.plain
                .push_str(self.text.get(start..code_end).unwrap_or(""));
            self.cursor = code_end;
        } else {
            self.plain.push_str(after.get(..=tag_end).unwrap_or(""));
            self.cursor = body_start;
        }
    }
}

fn push_spans(lines: &mut Vec<CardLine>, text: &str, kind: TextSpanKind) {
    match kind {
        TextSpanKind::Plain => {
            for run in styled_text(text) {
                let run_kind = span_kind(&run);
                SpanWriter::new(lines, run_kind, &run).text(&run.text);
            }
        }
        TextSpanKind::Code => {
            let empty = TextRun::default();
            SpanWriter::new(lines, kind, &empty).text(text);
        }
    }
}

const fn span_kind(run: &TextRun) -> TextSpanKind {
    if run.is_code() {
        TextSpanKind::Code
    } else {
        TextSpanKind::Plain
    }
}

struct SpanWriter<'a> {
    lines: &'a mut Vec<CardLine>,
    kind: TextSpanKind,
    run: &'a TextRun,
}

impl<'a> SpanWriter<'a> {
    const fn new(
        lines: &'a mut Vec<CardLine>,
        kind: TextSpanKind,
        run: &'a TextRun,
    ) -> Self {
        Self { lines, kind, run }
    }

    fn text(mut self, text: &str) {
        let mut parts = text.split('\n');
        let first = parts.next().unwrap_or("");
        self.append(first);
        for part in parts {
            self.lines.push(CardLine { spans: Vec::new() });
            self.append(part);
        }
    }

    fn append(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.lines.is_empty() {
            self.lines.push(CardLine { spans: Vec::new() });
        }
        let Some(line) = self.lines.last_mut() else {
            return;
        };
        line.spans.push(TextSpan {
            text: text.to_owned(),
            kind: self.kind,
            foreground: self.run.foreground,
            background: self.run.background,
            effects: TextEffects {
                code: false,
                ..self.run.effects
            },
            link: self.run.link.clone(),
            ..Default::default()
        });
    }
}

fn parse_pre(input: &str, start: usize) -> Option<(CardBlock, usize)> {
    let rest = input.get(start..)?;
    let tag_end = rest.find('>')?;
    let open_tag = rest.get(..=tag_end)?;
    let body = rest.get(tag_end.saturating_add(1)..)?;
    let close = body.find("</pre>")?;
    let end = start
        .saturating_add(tag_end)
        .saturating_add(1)
        .saturating_add(close)
        .saturating_add("</pre>".len());
    let mut inner = body.get(..close)?;
    let mut language = language_from_tag(open_tag);
    if let Some(code_at) = inner.find("<code") {
        let code = inner.get(code_at..)?;
        if let Some(code_end) = code.find('>') {
            language =
                language.or_else(|| language_from_tag(code.get(..=code_end)?));
            let source = code.get(code_end.saturating_add(1)..)?;
            inner = source.get(..source.find("</code>")?).unwrap_or(source);
        }
    }
    let raw =
        decode_entities(&inner.replace("<br>", "\n").replace("<br/>", "\n"));
    let source = raw.strip_suffix('\n').unwrap_or(&raw);
    let lines = highlight_code(source, language.as_deref());
    Some((CardBlock::Code { language, lines }, end))
}

fn parse_fence(input: &str, start: usize) -> Option<(CardBlock, usize)> {
    let marker_len = input
        .get(start..)
        .map_or(3, |tail| tail.chars().take_while(|c| *c == '`').count())
        .max(3);
    let rest = input.get(start.saturating_add(marker_len)..)?;
    let info_end = rest.find('\n')?;
    let language = language_from_info(rest.get(..info_end)?);
    let body_start = start
        .saturating_add(marker_len)
        .saturating_add(info_end)
        .saturating_add(1);
    let body = input.get(body_start..)?;
    let mut offset = 0usize;
    let close = body.split_inclusive('\n').find_map(|line| {
        let trimmed = line.trim_end_matches('\n').trim_end_matches('\r');
        let count = trimmed.chars().take_while(|c| *c == '`').count();
        let found = (count >= marker_len
            && trimmed
                .get(count..)
                .is_some_and(|tail| tail.trim().is_empty()))
        .then_some(offset);
        offset = offset.saturating_add(line.len());
        found
    })?;
    let raw = body.get(..close)?;
    let source = raw
        .strip_suffix("\r\n")
        .or_else(|| raw.strip_suffix('\n'))
        .unwrap_or(raw);
    let tail = body.get(close..)?;
    let end = body_start.saturating_add(close).saturating_add(
        tail.find('\n')
            .map_or(tail.len(), |at| at.saturating_add(1)),
    );
    let lines = highlight_code(&decode_entities(source), language.as_deref());
    Some((CardBlock::Code { language, lines }, end))
}

fn language_from_info(info: &str) -> Option<String> {
    let token = info.split_whitespace().next()?;
    let normalized = token
        .trim_start_matches('.')
        .trim_matches(',')
        .to_ascii_lowercase();
    (!normalized.is_empty()).then_some(normalized)
}

fn language_from_tag(tag: &str) -> Option<String> {
    let lowered = tag.to_ascii_lowercase();
    if let Some(language) = tag_attribute(&lowered, "data-language") {
        return Some(language);
    }
    let classes = tag_attribute(&lowered, "class")?;
    classes
        .split_whitespace()
        .map(|token| token.trim_start_matches("language-"))
        .find(|token| !token.is_empty() && !matches!(*token, "code" | "hljs"))
        .map(str::to_owned)
}

fn tag_attribute(tag: &str, name: &str) -> Option<String> {
    let key = format!("{name}=");
    let at = tag.find(&key)?;
    let tail = tag.get(at.saturating_add(key.len())..)?;
    let quote = tail.chars().next();
    if quote == Some('"') || quote == Some('\'') {
        let mark = quote.unwrap_or('"');
        let inner = tail.get(1..)?;
        return inner
            .find(mark)
            .and_then(|end| inner.get(..end))
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
    }
    tail.split_whitespace()
        .next()
        .map(str::to_owned)
        .filter(|value| !value.is_empty())
}
