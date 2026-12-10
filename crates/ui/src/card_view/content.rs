//! Card content model: the blocks, runs, spans, and tokens a card draws.

use rune::Color;

/// Which half of a card is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Question,
    Answer,
}

/// One piece of card text with its own color override.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextRun {
    pub text: String,
    pub foreground: Option<Color>,
    pub background: Option<Color>,
    /// Math source and kind when this run is a math expression.
    pub source: String,
    pub kind: MathKind,
    pub math: bool,
    /// Inline code rendered in the monospace font.
    pub code: bool,
    /// Bold markup such as `b` and `strong` tags.
    pub bold: bool,
    /// Italic markup such as `i` and `em` tags.
    pub italic: bool,
    /// Underline markup such as `u` tags and underline text decoration.
    pub underline: bool,
    /// Strikethrough markup such as `s` and `del` tags.
    pub strikethrough: bool,
    /// Inside the active cloze deletion, so note type CSS can color it.
    pub cloze_active: bool,
    /// Address this run links to, when it sits inside an anchor.
    pub link: Option<String>,
}

/// A rendered card is a sequence of text and code blocks.
#[derive(Clone, Debug, PartialEq)]
pub enum CardBlock {
    Text(Vec<CardLine>),
    Code {
        language: Option<String>,
        lines: Vec<Vec<CodeSpan>>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct CardLine {
    pub spans: Vec<TextSpan>,
}

impl CardLine {
    #[must_use]
    pub fn text(&self) -> String {
        self.spans
            .iter()
            .map(|span| span.text.as_str())
            .collect::<String>()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextSpan {
    pub text: String,
    pub kind: TextSpanKind,
    pub foreground: Option<Color>,
    pub background: Option<Color>,
    /// Math source and kind when this span holds a typeset expression.
    pub source: String,
    pub math: bool,
    pub math_kind: MathKind,
    /// Bold markup such as `b` and `strong` tags.
    pub bold: bool,
    /// Italic markup such as `i` and `em` tags.
    pub italic: bool,
    /// Underline markup such as `u` tags and underline text decoration.
    pub underline: bool,
    /// Strikethrough markup such as `s` and `del` tags.
    pub strikethrough: bool,
    /// Inside the active cloze deletion, so note type CSS can color it.
    pub cloze_active: bool,
    /// Address this span links to, when it sits inside an anchor.
    pub link: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextSpanKind {
    #[default]
    Plain,
    Code,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeSpan {
    pub text: String,
    pub kind: TokenKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Plain,
    Comment,
    Keyword,
    Type,
    Function,
    String,
    Number,
    Operator,
    Punctuation,
}

/// One rendered cloze span.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClozeSegment {
    pub text: String,
    pub kind: ClozeKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClozeKind {
    Plain,
    ActiveQuestion,
    ActiveAnswer,
    Inactive,
}

/// `MathJax` markup in a field becomes these display spans. Anki stores inline
/// math between `\(` and `\)` and display math between `\[` and `\]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MathSegment {
    pub text: String,
    pub source: String,
    pub kind: MathKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MathKind {
    #[default]
    Text,
    Inline,
    Block,
}

/// Flattens structured card content into the plain text used by previews.
#[must_use]
pub fn blocks_text(blocks: &[CardBlock]) -> String {
    let mut output = String::new();
    for (index, block) in blocks.iter().enumerate() {
        if index > 0 {
            output.push('\n');
        }
        let lines = match block {
            CardBlock::Text(lines) => {
                lines.iter().map(CardLine::text).collect::<Vec<_>>()
            }
            CardBlock::Code { lines, .. } => lines
                .iter()
                .map(|line| {
                    line.iter()
                        .map(|span| span.text.as_str())
                        .collect::<String>()
                })
                .collect::<Vec<_>>(),
        };
        output.push_str(&lines.join("\n"));
    }
    output
}
