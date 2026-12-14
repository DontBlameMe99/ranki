use std::ops::Range;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::card_view::markup::inline::strip_tags;

const MAX_ALIGNED_CELLS: usize = 1_000_000;

const TAG_WINDOW: usize = 16;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Typing {
    pub combining: bool,
    pub ignore_case: bool,
    pub expected: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Plain,
    Good,
    Bad,
    Missed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comparison {
    pub typed: Option<Vec<Token>>,
    pub expected: Vec<Token>,
}

impl Token {
    fn new(kind: TokenKind, text: String) -> Self {
        Self { kind, text }
    }

    fn plain(text: &str) -> Self {
        Self::new(TokenKind::Plain, text.to_owned())
    }

    fn good(text: String) -> Self {
        Self::new(TokenKind::Good, text)
    }

    fn bad(text: String) -> Self {
        Self::new(TokenKind::Bad, text)
    }

    fn missed(text: String) -> Self {
        Self::new(TokenKind::Missed, text)
    }
}

#[must_use]
pub fn strip_expected(field: &str) -> String {
    let text = strip_tags(&collapse_line_breaks(&without_media_tags(field)));
    text.replace('\n', " ").trim().to_owned()
}

fn collapse_line_breaks(field: &str) -> String {
    let mut output = String::with_capacity(field.len());
    let mut rest = field;
    while !rest.is_empty() {
        let Some(break_len) = line_break_len(rest) else {
            let character = rest.chars().next().unwrap_or_default();
            output.push(character);
            rest = rest.get(character.len_utf8()..).unwrap_or("");
            continue;
        };
        output.push(' ');
        let mut run = break_len;
        while let Some(more) = line_break_len(rest.get(run..).unwrap_or("")) {
            run = run.saturating_add(more);
        }
        rest = rest.get(run..).unwrap_or("");
    }
    output
}

fn line_break_len(rest: &str) -> Option<usize> {
    if rest.starts_with('\n') {
        return Some(1);
    }
    if !rest.starts_with('<') {
        return None;
    }
    let end = rest
        .char_indices()
        .take(TAG_WINDOW)
        .find_map(|(at, character)| (character == '>').then_some(at))?;
    let tag = rest.get(1..end)?.trim().to_ascii_lowercase();
    let name = tag.trim_end_matches('/').trim_end();
    matches!(name, "br" | "div" | "/div").then(|| end.saturating_add(1))
}

#[must_use]
pub fn compare(typing: &Typing, typed: &str) -> Comparison {
    let expected = typing.expected.as_str();
    if typed.is_empty() {
        return Comparison {
            typed: None,
            expected: vec![Token::plain(expected)],
        };
    }
    let normalized =
        Normalized::new(typed, expected, typing.combining, typing.ignore_case);
    if normalized.typed == normalized.expected {
        return Comparison {
            typed: None,
            expected: vec![Token::good(expected.to_owned())],
        };
    }
    let (typed_tokens, expected_tokens) = normalized.tokens();
    Comparison {
        typed: Some(typed_tokens),
        expected: expected_tokens,
    }
}

fn without_media_tags(field: &str) -> String {
    const OPENERS: [&str; 2] = ["[sound:", "[anki:play:"];
    let mut output = String::with_capacity(field.len());
    let mut rest = field;
    loop {
        let start = OPENERS.iter().filter_map(|tag| rest.find(tag)).min();
        let Some(start) = start else {
            output.push_str(rest);
            return output;
        };
        output.push_str(rest.get(..start).unwrap_or(""));
        let tail = rest.get(start..).unwrap_or("");
        if let Some(end) = tail.find(']') {
            rest = tail.get(end.saturating_add(1)..).unwrap_or("");
        } else {
            output.push_str(tail);
            return output;
        }
    }
}

struct Normalized {
    typed: Vec<char>,
    typed_display: Vec<char>,
    typed_map: Vec<usize>,
    expected: Vec<char>,
    display: Vec<String>,
    expected_map: Vec<usize>,
    typed_shown: std::cell::RefCell<Vec<bool>>,
    expected_shown: std::cell::RefCell<Vec<bool>>,
}

struct Run {
    kind: RunKind,
    typed: Range<usize>,
    expected: Range<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RunKind {
    Same,
    Changed,
    TypedOnly,
    ExpectedOnly,
}

#[derive(Clone, Copy)]
enum Step {
    Same,
    Typed,
    Expected,
}

fn fold_compare(
    original: &[char],
    ignore_case: bool,
) -> (Vec<char>, Vec<usize>) {
    if !ignore_case {
        return (original.to_vec(), (0..original.len()).collect());
    }
    // Case folding maps both sigma forms to one letter; whole-string lowercasing keeps the final form apart.
    let folded: Vec<char> = original
        .iter()
        .collect::<String>()
        .to_lowercase()
        .chars()
        .map(|character| if character == 'ς' { 'σ' } else { character })
        .collect();
    let mut map = Vec::with_capacity(folded.len());
    for (index, character) in original.iter().enumerate() {
        map.extend(std::iter::repeat_n(
            index,
            character.to_lowercase().count(),
        ));
    }
    map.truncate(folded.len());
    while map.len() < folded.len() {
        map.push(original.len().saturating_sub(1));
    }
    (folded, map)
}

fn shown_indices(
    map: &[usize],
    range: &Range<usize>,
    shown: &std::cell::RefCell<Vec<bool>>,
) -> Vec<usize> {
    let mut seen = shown.borrow_mut();
    let mut indices = Vec::new();
    for index in map.get(range.clone()).unwrap_or_default() {
        if let Some(slot) = seen.get_mut(*index)
            && !*slot
        {
            *slot = true;
            indices.push(*index);
        }
    }
    indices
}
#[expect(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "the comparison walks indices of its own character arrays"
)]
impl Normalized {
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "combining and ignore_case are the two typing modifiers"
    )]
    fn new(
        typed: &str,
        expected: &str,
        combining: bool,
        ignore_case: bool,
    ) -> Self {
        if combining {
            let typed_original = typed.nfc().collect::<Vec<_>>();
            let expected_original = expected.nfc().collect::<Vec<_>>();
            let display = expected_original
                .iter()
                .map(char::to_string)
                .collect::<Vec<_>>();
            let typed_len = typed_original.len();
            let expected_len = display.len();
            let (typed_chars, typed_map) =
                fold_compare(&typed_original, ignore_case);
            let (expected_chars, expected_map) =
                fold_compare(&expected_original, ignore_case);
            return Self {
                typed: typed_chars,
                typed_display: typed_original,
                typed_map,
                expected: expected_chars,
                display,
                expected_map,
                typed_shown: std::cell::RefCell::new(vec![false; typed_len]),
                expected_shown: std::cell::RefCell::new(vec![
                    false;
                    expected_len
                ]),
            };
        }
        let typed_original = typed
            .nfkd()
            .filter(|character| !is_combining_mark(*character))
            .collect::<Vec<_>>();
        let mut stripped = Vec::new();
        let mut display: Vec<String> = Vec::new();
        for character in expected.nfkd() {
            if is_combining_mark(character) {
                if let Some(last) = display.last_mut() {
                    last.push(character);
                }
            } else {
                stripped.push(character);
                display.push(character.to_string());
            }
        }
        let typed_len = typed_original.len();
        let expected_len = display.len();
        let (typed_chars, typed_map) =
            fold_compare(&typed_original, ignore_case);
        let (expected_chars, expected_map) =
            fold_compare(&stripped, ignore_case);
        Self {
            typed: typed_chars,
            typed_display: typed_original,
            typed_map,
            expected: expected_chars,
            display,
            expected_map,
            typed_shown: std::cell::RefCell::new(vec![false; typed_len]),
            expected_shown: std::cell::RefCell::new(vec![false; expected_len]),
        }
    }

    fn typed_text(&self, range: Range<usize>) -> String {
        shown_indices(&self.typed_map, &range, &self.typed_shown)
            .iter()
            .copied()
            .filter_map(|index| self.typed_display.get(index))
            .collect()
    }

    fn expected_text(&self, range: Range<usize>) -> String {
        shown_indices(&self.expected_map, &range, &self.expected_shown)
            .iter()
            .copied()
            .filter_map(|index| self.display.get(index))
            .cloned()
            .collect()
    }

    fn tokens(&self) -> (Vec<Token>, Vec<Token>) {
        let mut typed_tokens = Vec::new();
        let mut expected_tokens = Vec::new();
        for run in self.runs() {
            match run.kind {
                RunKind::Same => {
                    typed_tokens.push(Token::good(self.typed_text(run.typed)));
                    expected_tokens
                        .push(Token::good(self.expected_text(run.expected)));
                }
                RunKind::TypedOnly => {
                    typed_tokens.push(Token::bad(self.typed_text(run.typed)));
                }
                RunKind::ExpectedOnly => {
                    let missing = run.expected.len();
                    typed_tokens.push(Token::missed("-".repeat(missing)));
                    expected_tokens
                        .push(Token::missed(self.expected_text(run.expected)));
                }
                RunKind::Changed => {
                    typed_tokens.push(Token::bad(self.typed_text(run.typed)));
                    expected_tokens
                        .push(Token::missed(self.expected_text(run.expected)));
                }
            }
        }
        (typed_tokens, expected_tokens)
    }

    fn runs(&self) -> Vec<Run> {
        let typed = self.typed.len();
        let expected = self.expected.len();
        if typed.saturating_mul(expected) > MAX_ALIGNED_CELLS {
            return vec![Run {
                kind: RunKind::Changed,
                typed: 0..typed,
                expected: 0..expected,
            }];
        }
        let mut runs = Vec::new();
        let (mut typed_at, mut expected_at) = (0usize, 0usize);
        let steps = self.steps();
        let groups = steps.chunk_by(|left, right| {
            matches!(left, Step::Same) == matches!(right, Step::Same)
        });
        for group in groups {
            let same = matches!(group.first(), Some(Step::Same));
            let typed_len = group
                .iter()
                .filter(|step| matches!(step, Step::Same | Step::Typed))
                .count();
            let expected_len = group
                .iter()
                .filter(|step| matches!(step, Step::Same | Step::Expected))
                .count();
            let kind = match (same, typed_len, expected_len) {
                (true, ..) => RunKind::Same,
                (false, 0, _) => RunKind::ExpectedOnly,
                (false, _, 0) => RunKind::TypedOnly,
                (false, ..) => RunKind::Changed,
            };
            runs.push(Run {
                kind,
                typed: typed_at..typed_at.saturating_add(typed_len),
                expected: expected_at..expected_at.saturating_add(expected_len),
            });
            typed_at = typed_at.saturating_add(typed_len);
            expected_at = expected_at.saturating_add(expected_len);
        }
        runs
    }

    fn steps(&self) -> Vec<Step> {
        let typed = &self.typed;
        let expected = &self.expected;
        let width = expected.len().saturating_add(1);
        let mut table = vec![0u32; typed.len().saturating_add(1) * width];
        for i in 0..typed.len() {
            for j in 0..expected.len() {
                let here = i * width + j;
                let value = if typed[i] == expected[j] {
                    table[here].saturating_add(1)
                } else {
                    table[(i + 1) * width + j].max(table[i * width + j + 1])
                };
                table[(i + 1) * width + j + 1] = value;
            }
        }
        let mut steps =
            Vec::with_capacity(typed.len().saturating_add(expected.len()));
        let (mut i, mut j) = (typed.len(), expected.len());
        while i > 0 || j > 0 {
            if i > 0 && j > 0 && typed[i - 1] == expected[j - 1] {
                steps.push(Step::Same);
                i -= 1;
                j -= 1;
            } else if j > 0
                && (i == 0
                    || table[(i - 1) * width + j] <= table[i * width + j - 1])
            {
                steps.push(Step::Expected);
                j -= 1;
            } else {
                steps.push(Step::Typed);
                i -= 1;
            }
        }
        steps.reverse();
        steps
    }
}

#[cfg(test)]
mod tests {
    use super::{Token, TokenKind, Typing, compare, strip_expected};

    fn typing(expected: &str) -> Typing {
        Typing {
            combining: true,
            ignore_case: false,
            expected: strip_expected(expected),
        }
    }

    fn token(kind: TokenKind, text: &str) -> Token {
        Token {
            kind,
            text: text.to_owned(),
        }
    }

    #[test]
    fn case_and_surrounding_space_are_compared_like_anki() {
        for typed in ["paris", " Paris", "Paris ", "  Paris  "] {
            let comparison = compare(&typing("Paris"), typed);
            assert!(
                comparison.typed.is_some(),
                "{typed:?} must not count as right, as in Anki"
            );
        }
        assert_eq!(
            compare(&typing("Paris"), "paris").typed,
            Some(vec![
                token(TokenKind::Bad, "p"),
                token(TokenKind::Good, "aris"),
            ])
        );
        let mut prompt = typing("Paris");
        prompt.ignore_case = true;
        assert_eq!(compare(&prompt, "paris").typed, None);
    }
}
