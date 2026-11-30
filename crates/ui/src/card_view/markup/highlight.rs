//! Syntax highlighting for the languages Anki code blocks carry.

use crate::card_view::content::{CodeSpan, TokenKind};

#[must_use]
pub(super) fn highlight_code(
    code: &str,
    language: Option<&str>,
) -> Vec<Vec<CodeSpan>> {
    code.split('\n')
        .map(|line| highlight_line(line, language))
        .collect()
}

#[must_use]
fn highlight_line(line: &str, language: Option<&str>) -> Vec<CodeSpan> {
    let syntax = Syntax::from_language(language);
    let chars = line.char_indices().collect::<Vec<_>>();
    let mut spans = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let (_, current) = chars[index];
        if let Some(closing) = syntax.comment_at(&chars, index) {
            let tail = chars
                .get(index..)
                .unwrap_or(&[])
                .iter()
                .map(|(_, c)| *c)
                .collect::<String>();
            let (end, closed) = match closing {
                Comment::Line => (tail.len(), false),
                Comment::Block(mark) => {
                    tail.find(mark).map_or((tail.len(), false), |at| {
                        (at.saturating_add(mark.len()), true)
                    })
                }
            };
            push_span(
                &mut spans,
                TokenKind::Comment,
                tail.get(..end).unwrap_or(""),
            );
            index = if closed {
                index.saturating_add(
                    tail.get(..end).map_or(0, |part| part.chars().count()),
                )
            } else {
                chars.len()
            };
            continue;
        }
        if current == '"'
            || current == '\''
            || (current == '`' && syntax.has_backticks())
        {
            let end = string_end(&chars, index, current, syntax);
            let text = slice(&chars, line, index, end);
            push_span(&mut spans, TokenKind::String, text);
            index = end;
            continue;
        }
        if current.is_ascii_digit() {
            let mut end = index.saturating_add(1);
            while let Some((_, character)) = chars.get(end) {
                if character.is_ascii_alphanumeric()
                    || matches!(character, '_' | '.')
                {
                    end = end.saturating_add(1);
                } else {
                    break;
                }
            }
            push_span(
                &mut spans,
                TokenKind::Number,
                slice(&chars, line, index, end),
            );
            index = end;
            continue;
        }
        if current.is_alphabetic() || current == '_' {
            let mut end = index.saturating_add(1);
            while let Some((_, character)) = chars.get(end) {
                if character.is_alphanumeric() || *character == '_' {
                    end = end.saturating_add(1);
                } else {
                    break;
                }
            }
            let word = slice(&chars, line, index, end);
            let kind = if syntax.is_keyword(word) {
                TokenKind::Keyword
            } else if chars.get(end).is_some_and(|(_, c)| *c == '(') {
                TokenKind::Function
            } else if syntax.is_type(word) {
                TokenKind::Type
            } else {
                TokenKind::Plain
            };
            push_span(&mut spans, kind, word);
            index = end;
            continue;
        }
        if is_operator(current) {
            let mut end = index.saturating_add(1);
            while let Some((_, character)) = chars.get(end) {
                if is_operator(*character) {
                    end = end.saturating_add(1);
                } else {
                    break;
                }
            }
            push_span(
                &mut spans,
                TokenKind::Operator,
                slice(&chars, line, index, end),
            );
            index = end;
            continue;
        }
        let kind = if current.is_whitespace() {
            TokenKind::Plain
        } else {
            TokenKind::Punctuation
        };
        push_span(
            &mut spans,
            kind,
            slice(&chars, line, index, index.saturating_add(1)),
        );
        index = index.saturating_add(1);
    }
    spans
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Comment {
    Line,
    Block(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Syntax {
    Rust,
    Python,
    Javascript,
    Shell,
    Json,
    Sql,
    CStyle,
    Css,
    Html,
    Generic,
}

impl Syntax {
    fn from_language(language: Option<&str>) -> Self {
        match language.unwrap_or("").to_ascii_lowercase().as_str() {
            "rs" | "rust" => Self::Rust,
            "py" | "python" | "python3" => Self::Python,
            "js" | "jsx" | "javascript" | "ts" | "tsx" | "typescript" => {
                Self::Javascript
            }
            "sh" | "bash" | "zsh" | "shell" | "console" => Self::Shell,
            "json" | "jsonc" => Self::Json,
            "sql" => Self::Sql,
            "c" | "cc" | "cpp" | "c++" | "h" | "hpp" | "java" | "go" | "cs"
            | "csharp" => Self::CStyle,
            "css" | "scss" => Self::Css,
            "html" | "xml" => Self::Html,
            _ => Self::Generic,
        }
    }

    const fn comment_prefixes(self) -> &'static [&'static str] {
        match self {
            Self::Python | Self::Shell => &["#"],
            Self::Sql => &["--", "/*"],
            Self::Json => &[],
            Self::Html => &["<!--"],
            Self::Css
            | Self::CStyle
            | Self::Rust
            | Self::Javascript
            | Self::Generic => &["//", "/*"],
        }
    }

    fn comment_at(
        self,
        chars: &[(usize, char)],
        index: usize,
    ) -> Option<Comment> {
        self.comment_prefixes().iter().find_map(|prefix| {
            let found = prefix.chars().enumerate().all(|(offset, expected)| {
                chars
                    .get(index.saturating_add(offset))
                    .is_some_and(|(_, c)| *c == expected)
            });
            let comment = match *prefix {
                "/*" => Comment::Block("*/"),
                "<!--" => Comment::Block("-->"),
                _ => Comment::Line,
            };
            found.then_some(comment)
        })
    }

    const fn has_backticks(self) -> bool {
        matches!(self, Self::Javascript | Self::Shell | Self::Generic)
    }

    fn is_keyword(self, word: &str) -> bool {
        let keywords = match self {
            Self::Rust => RUST_KEYWORDS,
            Self::Python => PYTHON_KEYWORDS,
            Self::Javascript => JAVASCRIPT_KEYWORDS,
            Self::Shell => SHELL_KEYWORDS,
            Self::Json => JSON_KEYWORDS,
            Self::Sql => SQL_KEYWORDS,
            Self::CStyle => CSTYLE_KEYWORDS,
            Self::Css | Self::Html | Self::Generic => COMMON_KEYWORDS,
        };
        keywords
            .iter()
            .any(|keyword| keyword.eq_ignore_ascii_case(word))
    }

    fn is_type(self, word: &str) -> bool {
        let types = match self {
            Self::Rust => RUST_TYPES,
            Self::Python => PYTHON_TYPES,
            Self::Javascript => JAVASCRIPT_TYPES,
            Self::CStyle => CSTYLE_TYPES,
            Self::Sql => SQL_TYPES,
            Self::Json
            | Self::Shell
            | Self::Css
            | Self::Html
            | Self::Generic => COMMON_TYPES,
        };
        types
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(word))
            || word.chars().next().is_some_and(char::is_uppercase)
    }
}

const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn",
    "else", "enum", "false", "fn", "for", "if", "impl", "in", "let", "loop",
    "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self",
    "static", "struct", "super", "trait", "true", "type", "unsafe", "use",
    "where", "while",
];
const PYTHON_KEYWORDS: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "False", "finally", "for", "from",
    "global", "if", "import", "in", "is", "lambda", "None", "nonlocal", "not",
    "or", "pass", "raise", "return", "True", "try", "while", "with", "yield",
];
const JAVASCRIPT_KEYWORDS: &[&str] = &[
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "default",
    "delete",
    "else",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "from",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "of",
    "private",
    "protected",
    "public",
    "readonly",
    "return",
    "static",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "var",
    "while",
];
const SHELL_KEYWORDS: &[&str] = &[
    "case", "cd", "do", "done", "echo", "elif", "else", "esac", "export", "fi",
    "for", "function", "if", "in", "local", "return", "set", "source", "then",
    "while",
];
const JSON_KEYWORDS: &[&str] = &["false", "null", "true"];
const SQL_KEYWORDS: &[&str] = &[
    "and", "as", "by", "create", "delete", "drop", "false", "from", "group",
    "insert", "into", "join", "limit", "not", "null", "on", "or", "order",
    "select", "set", "table", "true", "update", "values", "where",
];
const CSTYLE_KEYWORDS: &[&str] = &[
    "bool",
    "break",
    "case",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "defer",
    "delete",
    "double",
    "else",
    "false",
    "final",
    "float",
    "for",
    "func",
    "go",
    "if",
    "include",
    "int",
    "make",
    "map",
    "namespace",
    "new",
    "nil",
    "private",
    "public",
    "range",
    "return",
    "static",
    "struct",
    "switch",
    "template",
    "true",
    "void",
    "while",
];
const COMMON_KEYWORDS: &[&str] = &[
    "and", "break", "class", "const", "continue", "else", "false", "fn", "for",
    "from", "function", "if", "import", "in", "let", "new", "not", "null",
    "or", "return", "true", "while",
];
const RUST_TYPES: &[&str] = &[
    "bool", "char", "f32", "f64", "i16", "i32", "i64", "isize", "Option",
    "Result", "str", "String", "u16", "u32", "u64", "usize", "Vec",
];
const PYTHON_TYPES: &[&str] = &[
    "bool", "bytes", "dict", "float", "int", "list", "object", "set", "str",
    "tuple",
];
const JAVASCRIPT_TYPES: &[&str] = &[
    "Array", "Date", "Map", "number", "object", "Promise", "RegExp", "Set",
    "string", "boolean",
];
const CSTYLE_TYPES: &[&str] = &[
    "bool", "byte", "char", "double", "float", "int", "long", "short",
    "size_t", "string", "uchar", "uint", "void",
];
const SQL_TYPES: &[&str] = &["INTEGER", "REAL", "TEXT", "BLOB"];
const COMMON_TYPES: &[&str] = &["bool", "float", "int", "str", "string"];

fn slice<'a>(
    chars: &[(usize, char)],
    line: &'a str,
    start: usize,
    end: usize,
) -> &'a str {
    let from = chars.get(start).map_or(0, |(at, _)| *at);
    let to = chars.get(end).map_or(line.len(), |(at, _)| *at);
    line.get(from..to).unwrap_or("")
}

fn string_end(
    chars: &[(usize, char)],
    start: usize,
    quote: char,
    syntax: Syntax,
) -> usize {
    let mut end = start.saturating_add(1);
    let mut escaped = false;
    let mut triple = false;
    if syntax == Syntax::Python
        && chars.get(end).is_some_and(|(_, c)| *c == quote)
        && chars
            .get(end.saturating_add(1))
            .is_some_and(|(_, c)| *c == quote)
    {
        triple = true;
        end = end.saturating_add(2);
    }
    let limit = if triple { 3 } else { 1 };
    while let Some((_, character)) = chars.get(end) {
        if escaped {
            escaped = false;
        } else if *character == '\\' {
            escaped = true;
        } else if *character == quote {
            let mut close = end.saturating_add(1);
            let mut count: usize = 1;
            while count < limit
                && chars.get(close).is_some_and(|(_, c)| *c == quote)
            {
                close = close.saturating_add(1);
                count = count.saturating_add(1);
            }
            if count == limit {
                return close;
            }
        }
        end = end.saturating_add(1);
    }
    end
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

fn is_operator(character: char) -> bool {
    matches!(
        character,
        '+' | '-'
            | '*'
            | '/'
            | '%'
            | '='
            | '<'
            | '>'
            | '!'
            | '&'
            | '|'
            | '^'
            | '~'
            | '?'
    )
}
