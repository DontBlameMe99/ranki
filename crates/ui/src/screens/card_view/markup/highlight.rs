use rune_kit::syntax::{self, Paint, Syntax};

use crate::card_view::content::{CodeSpan, TokenKind};

#[must_use]
pub(super) fn highlight_code(
    code: &str,
    language: Option<&str>,
) -> Vec<Vec<CodeSpan>> {
    let highlights = syntax::highlight(language, code);
    let mut lines = vec![Vec::new()];
    let mut cursor = 0usize;
    for (range, paint) in highlights.iter() {
        let plain = code.get(cursor..range.start).unwrap_or("");
        append(&mut lines, plain, TokenKind::Plain);
        let token = code.get(range.start..range.end).unwrap_or("");
        append(&mut lines, token, token_kind(*paint));
        cursor = range.end;
    }
    let tail = code.get(cursor..).unwrap_or("");
    append(&mut lines, tail, TokenKind::Plain);
    lines
}

fn append(lines: &mut Vec<Vec<CodeSpan>>, text: &str, kind: TokenKind) {
    for (offset, piece) in text.split('\n').enumerate() {
        if offset > 0 {
            lines.push(Vec::new());
        }
        if let Some(spans) = lines.last_mut() {
            push_span(spans, kind, piece);
        }
    }
}

const fn token_kind(paint: Paint) -> TokenKind {
    match paint {
        Paint::Kind(Syntax::Keyword) => TokenKind::Keyword,
        Paint::Kind(Syntax::String | Syntax::Regex) => TokenKind::String,
        Paint::Kind(Syntax::Number) => TokenKind::Number,
        Paint::Kind(Syntax::Comment) => TokenKind::Comment,
        Paint::Kind(Syntax::Type | Syntax::Property) => TokenKind::Type,
        Paint::Kind(Syntax::Function) => TokenKind::Function,
        Paint::Kind(Syntax::Punctuation) => TokenKind::Punctuation,
        Paint::Kind(Syntax::Operator) => TokenKind::Operator,
        Paint::Kind(_) | Paint::Color(_) => TokenKind::Plain,
    }
}

fn push_span(spans: &mut Vec<CodeSpan>, kind: TokenKind, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut()
        && last.kind == kind
    {
        last.text.push_str(text);
        return;
    }
    spans.push(CodeSpan {
        text: text.to_owned(),
        kind,
    });
}
