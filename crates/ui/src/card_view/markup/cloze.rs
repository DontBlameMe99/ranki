//! Cloze deletions: masking, revealing, and inactive text for one card side.

use crate::card_view::content::{ClozeKind, ClozeSegment, Side};

/// A cloze match together with its source range in the rendered markup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClozeSpan {
    pub start: usize,
    pub end: usize,
    /// Source range whose text matches `segment.text`, when it does.
    pub label_start: usize,
    pub label_end: usize,
    pub segment: ClozeSegment,
}

/// Renders a cloze field for a one-based card number and side, keeping ranges.
#[must_use]
pub fn cloze_spans(text: &str, ordinal: u16, side: Side) -> Vec<ClozeSpan> {
    let number = ordinal.saturating_add(1);
    let mut spans = Vec::new();
    let mut cursor = 0usize;
    while let Some(rest) = text.get(cursor..) {
        let Some(start) = rest.find("{{c") else {
            push_plain(&mut spans, text, cursor, text.len());
            break;
        };
        let start = cursor.saturating_add(start);
        push_plain(&mut spans, text, cursor, start);
        let Some(rest) = text.get(start.saturating_add(2)..) else {
            break;
        };
        let Some(separator) = rest.find("::") else {
            push_plain(&mut spans, text, start, text.len());
            break;
        };
        let numbers = rest
            .get(..separator)
            .unwrap_or("")
            .trim()
            .trim_start_matches('c');
        let active = numbers
            .split(',')
            .filter_map(|value| value.trim().parse::<u32>().ok())
            .any(|value| u32::from(number) == value);
        let body_start = start
            .saturating_add(2)
            .saturating_add(separator)
            .saturating_add(2);
        let Some(body) =
            text.get(body_start..).and_then(|value| value.find("}}"))
        else {
            break;
        };
        let content = text
            .get(body_start..body_start.saturating_add(body))
            .unwrap_or("");
        let (answer, hint) = content.split_once("::").unwrap_or((content, ""));
        let kind = if active {
            match side {
                Side::Question => ClozeKind::ActiveQuestion,
                Side::Answer => ClozeKind::ActiveAnswer,
            }
        } else {
            ClozeKind::Inactive
        };
        let label = match kind {
            ClozeKind::ActiveQuestion if hint.is_empty() => "[…]".to_owned(),
            ClozeKind::ActiveQuestion => format!("[{hint}]"),
            ClozeKind::ActiveAnswer | ClozeKind::Inactive => answer.to_owned(),
            ClozeKind::Plain => answer.to_owned(),
        };
        let end = body_start.saturating_add(body).saturating_add(2);
        spans.push(ClozeSpan {
            start,
            end,
            label_start: match kind {
                ClozeKind::ActiveQuestion => start,
                ClozeKind::Plain
                | ClozeKind::ActiveAnswer
                | ClozeKind::Inactive => body_start,
            },
            label_end: match kind {
                ClozeKind::ActiveQuestion => start,
                ClozeKind::Plain
                | ClozeKind::ActiveAnswer
                | ClozeKind::Inactive => {
                    body_start.saturating_add(answer.len())
                }
            },
            segment: ClozeSegment { text: label, kind },
        });
        cursor = end;
    }
    spans
}

/// Renders a cloze field for a one-based card number and side.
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

fn push_plain(
    spans: &mut Vec<ClozeSpan>,
    text: &str,
    start: usize,
    end: usize,
) {
    let slice = text.get(start..end).unwrap_or("");
    if !slice.is_empty() {
        spans.push(ClozeSpan {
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
