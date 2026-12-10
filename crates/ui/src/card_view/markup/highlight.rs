//! Syntax highlighting for the languages Anki code blocks carry.

use rune_kit::syntax::{self, Paint, Syntax};

use crate::card_view::content::{CodeSpan, TokenKind};

/// Highlights `code` as `language`, one span list per line.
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

/// Pushes `text` onto the last of `lines`, starting one at each line end.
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

/// rune's kinds that a card has no separate color for draw in the text color.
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

#[cfg(test)]
mod tests {
    use super::{TokenKind, highlight_code, syntax};
    use crate::card_view::content::CodeSpan;

    fn line(spans: &[(&str, TokenKind)]) -> Vec<CodeSpan> {
        spans
            .iter()
            .map(|(text, kind)| CodeSpan {
                text: (*text).to_owned(),
                kind: *kind,
            })
            .collect()
    }

    fn spans(code: &str, language: &str) -> Vec<Vec<CodeSpan>> {
        highlight_code(code, Some(language))
    }

    #[test]
    fn the_fences_real_decks_use_color() {
        let fences: &[(&[&str], &str)] = &[
            (&["rs", "rust"], "fn main() { let x = 1; }"),
            (&["py", "python"], "def f():\n    return 1"),
            (
                &["js", "jsx", "javascript", "ts", "tsx", "typescript"],
                "const x = 1;",
            ),
            (&["sh", "bash", "zsh", "shell"], "echo \"$x\""),
            (&["json", "jsonc"], "{\"a\": 1}"),
            (&["sql"], "SELECT a FROM t"),
            (
                &["c", "cc", "cpp", "c++", "h", "hpp"],
                "int f() { return 1; }",
            ),
            (&["java", "cs", "csharp"], "class A { }"),
            (&["go"], "func f() { }"),
            (&["css", "scss"], "a { color: red; }"),
            (&["html", "xml"], "<p>hi</p>"),
        ];
        for (names, code) in fences {
            for language in *names {
                assert!(syntax::known(language), "{language} is unknown");
                assert!(
                    spans(code, language)
                        .iter()
                        .flatten()
                        .any(|span| span.kind != TokenKind::Plain),
                    "{language} drew no colors"
                );
            }
        }
        // The old table knew these two, rune's 211 names do not, so they draw
        // plain. Pinned so a rune bump cannot change it silently.
        for language in ["python3", "console"] {
            assert!(!syntax::known(language), "{language} is known now");
        }
    }

    #[test]
    fn no_language_draws_plain_on_every_line() {
        for language in [None, Some("brainfuck")] {
            assert_eq!(
                highlight_code("if x:\n    y()\n", language),
                vec![
                    line(&[("if x:", TokenKind::Plain)]),
                    line(&[("    y()", TokenKind::Plain)]),
                    line(&[]),
                ],
                "{language:?}"
            );
        }
    }

    #[test]
    fn every_line_of_the_code_gets_a_span_list() {
        assert_eq!(spans("let x = 1;\n", "rust").len(), 2);
        assert_eq!(spans("", "rust").len(), 1);
        assert_eq!(spans("a\n\nb", "rust").len(), 3);
    }
}
