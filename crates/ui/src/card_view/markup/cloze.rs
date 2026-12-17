use crate::card_view::content::{ClozeKind, ClozeSegment, Side};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClozeSpan {
    pub start: usize,
    pub end: usize,
    pub label_start: usize,
    pub label_end: usize,
    pub segment: ClozeSegment,
}

#[must_use]
pub fn cloze_spans(text: &str, ordinal: u16, side: Side) -> Vec<ClozeSpan> {
    let parser = ClozeParser {
        text,
        number: u32::from(ordinal).saturating_add(1),
        side,
    };
    let mut builder = SpanBuilder::new(text);
    let mut cursor = 0usize;
    while let Some(rest) = text.get(cursor..) {
        let Some(offset) = rest.find("{{c") else {
            builder.push_plain(cursor, text.len());
            break;
        };
        let start = cursor.saturating_add(offset);
        builder.push_plain(cursor, start);
        let Some(parsed) = parser.marker(start) else {
            break;
        };
        let end = parsed.end;
        builder.push_cloze(parsed);
        cursor = end;
    }
    builder.spans
}

struct ParsedCloze {
    start: usize,
    end: usize,
    label_start: usize,
    label_end: usize,
    segment: ClozeSegment,
}

struct ClozeParser<'a> {
    text: &'a str,
    number: u32,
    side: Side,
}

impl ClozeParser<'_> {
    fn marker(&self, start: usize) -> Option<ParsedCloze> {
        let rest = self.text.get(start.saturating_add(2)..)?;
        let separator = rest.find("::")?;
        let numbers = rest
            .get(..separator)
            .unwrap_or("")
            .trim()
            .trim_start_matches('c');
        let active = numbers
            .split(',')
            .filter_map(|value| value.trim().parse::<u32>().ok())
            .any(|value| self.number == value);
        let body_start = start
            .saturating_add(2)
            .saturating_add(separator)
            .saturating_add(2);
        let body = self
            .text
            .get(body_start..)
            .and_then(|value| value.find("}}"))?;
        let content = self
            .text
            .get(body_start..body_start.saturating_add(body))
            .unwrap_or("");
        let (answer, hint) = content.split_once("::").unwrap_or((content, ""));
        let kind = match (active, self.side) {
            (true, Side::Question) => ClozeKind::ActiveQuestion,
            (true, Side::Answer) => ClozeKind::ActiveAnswer,
            (false, _) => ClozeKind::Inactive,
        };
        let label = marker_label(kind, answer, hint);
        let end = body_start.saturating_add(body).saturating_add(2);
        let plain_label_end = body_start.saturating_add(answer.len());
        let (label_start, label_end) = match kind {
            ClozeKind::ActiveQuestion => (start, start),
            ClozeKind::Plain
            | ClozeKind::ActiveAnswer
            | ClozeKind::Inactive => (body_start, plain_label_end),
        };
        Some(ParsedCloze {
            start,
            end,
            label_start,
            label_end,
            segment: ClozeSegment { text: label, kind },
        })
    }
}

fn marker_label(kind: ClozeKind, answer: &str, hint: &str) -> String {
    match kind {
        ClozeKind::ActiveQuestion if hint.is_empty() => "[…]".to_owned(),
        ClozeKind::ActiveQuestion => format!("[{hint}]"),
        ClozeKind::ActiveAnswer | ClozeKind::Inactive | ClozeKind::Plain => {
            answer.to_owned()
        }
    }
}

struct SpanBuilder<'a> {
    text: &'a str,
    spans: Vec<ClozeSpan>,
}

impl<'a> SpanBuilder<'a> {
    const fn new(text: &'a str) -> Self {
        Self {
            text,
            spans: Vec::new(),
        }
    }

    fn push_cloze(&mut self, parsed: ParsedCloze) {
        self.spans.push(ClozeSpan {
            start: parsed.start,
            end: parsed.end,
            label_start: parsed.label_start,
            label_end: parsed.label_end,
            segment: parsed.segment,
        });
    }

    fn push_plain(&mut self, start: usize, end: usize) {
        let slice = self.text.get(start..end).unwrap_or("");
        if !slice.is_empty() {
            self.spans.push(ClozeSpan {
                start,
                end,
                label_start: start,
                label_end: end,
                segment: ClozeSegment {
                    text: slice.to_owned(),
                    kind: ClozeKind::Plain,
                },
            });
        }
    }
}

#[must_use]
pub fn cloze_segments(
    text: &str,
    ordinal: u16,
    side: Side,
) -> Vec<ClozeSegment> {
    cloze_spans(text, ordinal, side)
        .into_iter()
        .map(|span| span.segment)
        .collect()
}
