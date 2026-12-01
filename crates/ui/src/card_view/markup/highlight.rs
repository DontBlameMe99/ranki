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
    fn spans_match_the_frozen_vectors() {
        assert_eq!(
            spans(
                "fn main() {\n    let total: u32 = add(1, 2) * 3; // sum\n    /* one\n       two */\n}",
                "rust"
            ),
            vec![
                line(&[
                    ("fn ", TokenKind::Keyword),
                    ("main", TokenKind::Function),
                    ("() {", TokenKind::Punctuation)
                ]),
                line(&[
                    ("    ", TokenKind::Punctuation),
                    ("let ", TokenKind::Keyword),
                    ("total", TokenKind::Plain),
                    (": ", TokenKind::Punctuation),
                    ("u32 ", TokenKind::Type),
                    ("= ", TokenKind::Operator),
                    ("add", TokenKind::Function),
                    ("(", TokenKind::Punctuation),
                    ("1", TokenKind::Number),
                    (", ", TokenKind::Punctuation),
                    ("2", TokenKind::Number),
                    (") ", TokenKind::Punctuation),
                    ("* ", TokenKind::Operator),
                    ("3", TokenKind::Number),
                    ("; ", TokenKind::Punctuation),
                    ("// sum", TokenKind::Comment)
                ]),
                line(&[("    /* one", TokenKind::Comment)]),
                line(&[("       two */", TokenKind::Comment)]),
                line(&[("}", TokenKind::Punctuation)]),
            ]
        );
        assert_eq!(
            spans(
                "def triple(n):\n    \"\"\"one\n    two\"\"\"\n    return n * 2  # tail",
                "python"
            ),
            vec![
                line(&[
                    ("def ", TokenKind::Keyword),
                    ("triple", TokenKind::Function),
                    ("(", TokenKind::Punctuation),
                    ("n", TokenKind::Plain),
                    ("):", TokenKind::Punctuation)
                ]),
                line(&[
                    ("    ", TokenKind::Punctuation),
                    ("\"\"\"one", TokenKind::String)
                ]),
                line(&[("    two\"\"\"", TokenKind::String)]),
                line(&[
                    ("    ", TokenKind::String),
                    ("return ", TokenKind::Keyword),
                    ("n ", TokenKind::Plain),
                    ("* ", TokenKind::Operator),
                    ("2  ", TokenKind::Number),
                    ("# tail", TokenKind::Comment)
                ]),
            ]
        );
        assert_eq!(
            spans(
                "const s = \"a \\\" b\";\nif (a >= b && c != d) { run(1 + 2); }",
                "js"
            ),
            vec![
                line(&[
                    ("const ", TokenKind::Keyword),
                    ("s ", TokenKind::Plain),
                    ("= ", TokenKind::Operator),
                    ("\"a ", TokenKind::String),
                    ("\\\"", TokenKind::Number),
                    (" b\"", TokenKind::String),
                    (";", TokenKind::Punctuation)
                ]),
                line(&[
                    ("if ", TokenKind::Keyword),
                    ("(", TokenKind::Punctuation),
                    ("a ", TokenKind::Plain),
                    (">= ", TokenKind::Operator),
                    ("b ", TokenKind::Plain),
                    ("&& ", TokenKind::Operator),
                    ("c ", TokenKind::Plain),
                    ("!= ", TokenKind::Operator),
                    ("d", TokenKind::Plain),
                    (") { ", TokenKind::Punctuation),
                    ("run", TokenKind::Function),
                    ("(", TokenKind::Punctuation),
                    ("1 ", TokenKind::Number),
                    ("+ ", TokenKind::Operator),
                    ("2", TokenKind::Number),
                    ("); }", TokenKind::Punctuation)
                ]),
            ]
        );
        assert_eq!(
            spans("for f in *.rs; do\n  echo \"$f\"  # each\ndone", "shell"),
            vec![
                line(&[
                    ("for ", TokenKind::Keyword),
                    ("f ", TokenKind::Plain),
                    ("in ", TokenKind::Keyword),
                    ("*.rs", TokenKind::Plain),
                    ("; ", TokenKind::Operator),
                    ("do", TokenKind::Keyword)
                ]),
                line(&[
                    ("  ", TokenKind::Keyword),
                    ("echo ", TokenKind::Function),
                    ("\"", TokenKind::String),
                    ("$f", TokenKind::Plain),
                    ("\"  ", TokenKind::String),
                    ("# each", TokenKind::Comment)
                ]),
                line(&[("done", TokenKind::Keyword)]),
            ]
        );
        assert_eq!(
            spans("{\"key\": true, \"n\": [1, 2]}", "json"),
            vec![line(&[
                ("{", TokenKind::Punctuation),
                ("\"key\"", TokenKind::Type),
                (": ", TokenKind::Punctuation),
                ("true", TokenKind::Number),
                (", ", TokenKind::Punctuation),
                ("\"n\"", TokenKind::Type),
                (": [", TokenKind::Punctuation),
                ("1", TokenKind::Number),
                (", ", TokenKind::Punctuation),
                ("2", TokenKind::Number),
                ("]}", TokenKind::Punctuation)
            ])]
        );
        assert_eq!(
            spans("SELECT a, b FROM t WHERE a = 1;", "sql"),
            vec![line(&[
                ("SELECT ", TokenKind::Keyword),
                ("a", TokenKind::Plain),
                (", ", TokenKind::Punctuation),
                ("b ", TokenKind::Plain),
                ("FROM ", TokenKind::Keyword),
                ("t ", TokenKind::Plain),
                ("WHERE ", TokenKind::Keyword),
                ("a ", TokenKind::Plain),
                ("= ", TokenKind::Operator),
                ("1", TokenKind::Number),
                (";", TokenKind::Punctuation)
            ])]
        );
        assert_eq!(
            spans(
                "#include <string>\nint add(int a, int b) { return a + b; }",
                "cpp"
            ),
            vec![
                line(&[
                    ("#include ", TokenKind::Keyword),
                    ("<string>", TokenKind::String)
                ]),
                line(&[
                    ("int ", TokenKind::Type),
                    ("add", TokenKind::Function),
                    ("(", TokenKind::Punctuation),
                    ("int ", TokenKind::Type),
                    ("a", TokenKind::Plain),
                    (", ", TokenKind::Punctuation),
                    ("int ", TokenKind::Type),
                    ("b", TokenKind::Plain),
                    (") { ", TokenKind::Punctuation),
                    ("return ", TokenKind::Keyword),
                    ("a ", TokenKind::Plain),
                    ("+ ", TokenKind::Operator),
                    ("b", TokenKind::Plain),
                    ("; }", TokenKind::Punctuation)
                ]),
            ]
        );
        assert_eq!(
            spans("body { color: red; margin: 0; }", "css"),
            vec![line(&[
                ("body ", TokenKind::Keyword),
                ("{ ", TokenKind::Punctuation),
                ("color", TokenKind::Type),
                (": ", TokenKind::Punctuation),
                ("red", TokenKind::Number),
                ("; ", TokenKind::Punctuation),
                ("margin", TokenKind::Type),
                (": ", TokenKind::Punctuation),
                ("0", TokenKind::Number),
                ("; }", TokenKind::Punctuation)
            ])]
        );
        assert_eq!(
            spans("<!-- note --><p class=\"x\">hi</p>", "html"),
            vec![line(&[
                ("<!-- note -->", TokenKind::Comment),
                ("<", TokenKind::Punctuation),
                ("p ", TokenKind::Keyword),
                ("class", TokenKind::Plain),
                ("=", TokenKind::Punctuation),
                ("\"x\"", TokenKind::String),
                (">", TokenKind::Punctuation),
                ("hi", TokenKind::Plain),
                ("</", TokenKind::Punctuation),
                ("p", TokenKind::Keyword),
                (">", TokenKind::Punctuation)
            ])]
        );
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
