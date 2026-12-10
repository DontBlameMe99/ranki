//! Card text split into plain text and `<pre>` or fenced code blocks.

use super::highlight::highlight_code;
use super::inline::{
    decode_entities, hidden_at, hides_element, is_void_element, styled_text,
    tag_name,
};
use crate::card_view::content::{
    CardBlock, CardLine, TextRun, TextSpan, TextSpanKind,
};

/// Parses Anki and fenced code blocks, leaving the rest as text spans.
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
        let fence = tail.find("```").map(|at| (at, 0u8, String::new()));
        let pre = tail.find("<pre").map(|at| (at, 1, String::new()));
        let tick = tail.find('`').map(|at| (at, 2, String::new()));
        let hidden =
            hidden_at(tail).map(|(at, _, closing)| (at, 3, closing.to_owned()));
        let code_tag = tail.find("<code").map(|at| (at, 4, String::new()));
        let display_none =
            display_none_at(tail).map(|(at, closing)| (at, 5, closing));
        let (at, kind, marker) =
            [fence, pre, tick, hidden, code_tag, display_none]
                .into_iter()
                .flatten()
                .min_by_key(|(at, kind, _)| {
                    (
                        *at,
                        if *kind == 5 {
                            0
                        } else {
                            kind.saturating_add(1)
                        },
                    )
                })?;
        match kind {
            0 => return Some((offset.saturating_add(at), true)),
            1 => return Some((offset.saturating_add(at), false)),
            2 => {
                let after = tail.get(at.saturating_add(1)..)?;
                if let Some(end) = after.find('`') {
                    offset = offset
                        .saturating_add(at)
                        .saturating_add(end)
                        .saturating_add(2);
                } else {
                    break;
                }
            }
            4 => {
                let after = tail.get(at.saturating_add("<code".len())..)?;
                if let Some(end) = after.find("</code>") {
                    offset = offset
                        .saturating_add(at)
                        .saturating_add("<code".len())
                        .saturating_add(end)
                        .saturating_add("</code>".len());
                } else {
                    break;
                }
            }
            _ => {
                let closing = marker;
                if let Some(end) = hidden_end(tail, at, &closing) {
                    offset = offset
                        .saturating_add(at)
                        .saturating_add(end)
                        .saturating_add(closing.len());
                } else {
                    break;
                }
            }
        }
    }
    None
}
/// The offset of the closing tag that ends a hidden region, tracking
/// nested elements with the same name so their closers do not end it early.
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
        if tag_name == name && !tag.ends_with("/>") {
            if is_close {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(start.saturating_sub(at));
                }
            } else {
                depth = depth.saturating_add(1);
            }
        }
        cursor = tag_end;
    }
    None
}
/// The first element hidden with `display: none` and its closing tag, so
/// blocks inside it stay hidden instead of becoming visible code.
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

fn earliest(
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
    let mut lines = Vec::new();
    let mut plain = String::new();
    let mut cursor = 0usize;
    while let Some(rest) = text.get(cursor..) {
        let hidden = hidden_at(rest);
        let tag = rest.find("<code").map(|at| (at, false));
        let tick = rest.find('`').map(|at| (at, true));
        let code = earliest(tag, tick);
        if let Some((at, _, closing)) = hidden
            && code.is_none_or(|(code_at, _)| at <= code_at)
        {
            plain.push_str(rest.get(..at).unwrap_or(""));
            let tail = rest.get(at..).unwrap_or("");
            if let Some(end) = tail.find(closing) {
                cursor = cursor
                    .saturating_add(at)
                    .saturating_add(end)
                    .saturating_add(closing.len());
            } else {
                break;
            }
            continue;
        }
        let Some((at, backtick)) = code else {
            plain.push_str(rest);
            break;
        };
        plain.push_str(rest.get(..at).unwrap_or(""));
        let start = cursor.saturating_add(at);
        if backtick {
            let after = text.get(start.saturating_add(1)..).unwrap_or("");
            if let Some(end) = after.find('`') {
                plain.push_str(
                    rest.get(at..at.saturating_add(end).saturating_add(2))
                        .unwrap_or(""),
                );
                cursor = start.saturating_add(end).saturating_add(2);
            } else {
                plain.push('`');
                cursor = start.saturating_add(1);
            }
        } else {
            let after = text.get(start..).unwrap_or("");
            let Some(tag_end) = after.find('>') else {
                plain.push_str("<code");
                cursor = start.saturating_add(5);
                continue;
            };
            let body_start = start.saturating_add(tag_end).saturating_add(1);
            let body = text.get(body_start..).unwrap_or("");
            if let Some(end) = body.find("</code>") {
                let code_end = body_start
                    .saturating_add(end)
                    .saturating_add("</code>".len());
                plain.push_str(text.get(start..code_end).unwrap_or(""));
                cursor = code_end;
            } else {
                plain.push_str(after.get(..=tag_end).unwrap_or(""));
                cursor = body_start;
            }
        }
    }
    push_spans(&mut lines, &plain, TextSpanKind::Plain);
    if !lines.is_empty() {
        blocks.push(CardBlock::Text(lines));
    }
}

fn push_spans(lines: &mut Vec<CardLine>, text: &str, kind: TextSpanKind) {
    match kind {
        TextSpanKind::Plain => {
            for run in styled_text(text) {
                let kind = if run.code {
                    TextSpanKind::Code
                } else {
                    TextSpanKind::Plain
                };
                push_parts(lines, &run.text, kind, &run);
            }
        }
        TextSpanKind::Code => {
            push_parts(lines, text, kind, &TextRun::default());
        }
    }
}

fn push_parts(
    lines: &mut Vec<CardLine>,
    text: &str,
    kind: TextSpanKind,
    run: &TextRun,
) {
    let mut parts = text.split('\n');
    let first = parts.next().unwrap_or("");
    append_span(lines, first, kind, run);
    for part in parts {
        lines.push(CardLine { spans: Vec::new() });
        append_span(lines, part, kind, run);
    }
}

fn append_span(
    lines: &mut Vec<CardLine>,
    text: &str,
    kind: TextSpanKind,
    run: &TextRun,
) {
    if text.is_empty() {
        return;
    }
    if lines.is_empty() {
        lines.push(CardLine { spans: Vec::new() });
    }
    if let Some(line) = lines.last_mut() {
        line.spans.push(TextSpan {
            text: text.to_owned(),
            kind,
            foreground: run.foreground,
            background: run.background,
            bold: run.bold,
            italic: run.italic,
            underline: run.underline,
            strikethrough: run.strikethrough,
            cloze_active: run.cloze_active,
            link: run.link.clone(),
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
    let token = token
        .trim_start_matches('.')
        .trim_matches(',')
        .to_ascii_lowercase();
    (!token.is_empty()).then_some(token)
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
