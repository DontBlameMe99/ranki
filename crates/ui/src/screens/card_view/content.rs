use rune::Color;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Question,
    Answer,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextEffects {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub cloze: bool,
    pub code: bool,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextRun {
    pub text: String,
    pub foreground: Option<Color>,
    pub background: Option<Color>,
    pub source: String,
    pub kind: MathKind,
    pub effects: TextEffects,
    pub link: Option<String>,
}

impl TextRun {
    #[must_use]
    pub const fn is_math(&self) -> bool {
        !matches!(self.kind, MathKind::Text)
    }

    #[must_use]
    pub const fn is_code(&self) -> bool {
        self.effects.code
    }
}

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
    pub source: String,
    pub math_kind: MathKind,
    pub effects: TextEffects,
    pub link: Option<String>,
}

impl TextSpan {
    #[must_use]
    pub const fn is_math(&self) -> bool {
        !matches!(self.math_kind, MathKind::Text)
    }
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
