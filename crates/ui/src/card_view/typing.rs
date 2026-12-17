use std::cell::RefCell;
use std::iter::repeat_n;
use std::ops::Range;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::card_view::markup::inline::strip_tags;

const MAX_ALIGNED_CELLS: usize = 1_000_000;

const TAG_WINDOW: usize = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Normalization {
    #[default]
    Decomposed,
    Combined,
}

impl Normalization {
    #[must_use]
    pub const fn from_combining(combining: bool) -> Self {
        if combining {
            Self::Combined
        } else {
            Self::Decomposed
        }
    }

    #[must_use]
    pub const fn combines(self) -> bool {
        matches!(self, Self::Combined)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaseMatching {
    #[default]
    Sensitive,
    Insensitive,
}

impl CaseMatching {
    #[must_use]
    pub const fn from_ignore_case(ignore_case: bool) -> Self {
        if ignore_case {
            Self::Insensitive
        } else {
            Self::Sensitive
        }
    }

    #[must_use]
    pub const fn ignores_case(self) -> bool {
        matches!(self, Self::Insensitive)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Typing {
    pub normalization: Normalization,
    pub case_matching: CaseMatching,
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
    const fn new(kind: TokenKind, text: String) -> Self {
        Self { kind, text }
    }

    fn plain(text: &str) -> Self {
        Self::new(TokenKind::Plain, text.to_owned())
    }

    const fn good(text: String) -> Self {
        Self::new(TokenKind::Good, text)
    }

    const fn bad(text: String) -> Self {
        Self::new(TokenKind::Bad, text)
    }

    const fn missed(text: String) -> Self {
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
        return plain_comparison(expected);
    }
    let normalized = Normalized::new(typed, expected, typing);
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

fn plain_comparison(expected: &str) -> Comparison {
    Comparison {
        typed: None,
        expected: vec![Token::plain(expected)],
    }
}

fn without_media_tags(field: &str) -> String {
    const OPENERS: [&str; 2] = ["[sound:", "[anki:play:"];
    let mut output = String::with_capacity(field.len());
    let mut rest = field;
    loop {
        let earliest = OPENERS.iter().filter_map(|tag| rest.find(tag)).min();
        let Some(start_at) = earliest else {
            output.push_str(rest);
            return output;
        };
        output.push_str(rest.get(..start_at).unwrap_or(""));
        let tail = rest.get(start_at..).unwrap_or("");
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
    typed_shown: RefCell<Vec<bool>>,
    expected_shown: RefCell<Vec<bool>>,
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
    matching: CaseMatching,
) -> (Vec<char>, Vec<usize>) {
    if !matching.ignores_case() {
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
        map.extend(repeat_n(index, character.to_lowercase().count()));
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
    shown: &RefCell<Vec<bool>>,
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
fn push_decomposed(
    stripped: &mut Vec<char>,
    display: &mut Vec<String>,
    character: char,
) {
    if !is_combining_mark(character) {
        stripped.push(character);
        display.push(character.to_string());
        return;
    }
    if let Some(last) = display.last_mut() {
        last.push(character);
    }
}

#[derive(Default)]
struct TokenPair {
    typed: Vec<Token>,
    expected: Vec<Token>,
}

impl Normalized {
    fn new(typed: &str, expected: &str, typing: &Typing) -> Self {
        if typing.normalization.combines() {
            Self::combined(typed, expected, typing.case_matching)
        } else {
            Self::decomposed(typed, expected, typing.case_matching)
        }
    }

    fn combined(typed: &str, expected: &str, matching: CaseMatching) -> Self {
        let typed_original = typed.nfc().collect::<Vec<_>>();
        let expected_original = expected.nfc().collect::<Vec<_>>();
        let display = expected_original
            .iter()
            .map(char::to_string)
            .collect::<Vec<_>>();
        let (typed_folded, typed_map) = fold_compare(&typed_original, matching);
        let (expected_folded, expected_map) =
            fold_compare(&expected_original, matching);
        let typed_len = typed_original.len();
        let expected_len = display.len();
        Self {
            typed: typed_folded,
            typed_display: typed_original,
            typed_map,
            expected: expected_folded,
            display,
            expected_map,
            typed_shown: RefCell::new(vec![false; typed_len]),
            expected_shown: RefCell::new(vec![false; expected_len]),
        }
    }

    fn decomposed(typed: &str, expected: &str, matching: CaseMatching) -> Self {
        let typed_original = typed
            .nfkd()
            .filter(|character| !is_combining_mark(*character))
            .collect::<Vec<_>>();
        let mut stripped = Vec::new();
        let mut display: Vec<String> = Vec::new();
        for character in expected.nfkd() {
            push_decomposed(&mut stripped, &mut display, character);
        }
        let (typed_folded, typed_map) = fold_compare(&typed_original, matching);
        let (expected_folded, expected_map) = fold_compare(&stripped, matching);
        let typed_len = typed_original.len();
        let expected_len = display.len();
        Self {
            typed: typed_folded,
            typed_display: typed_original,
            typed_map,
            expected: expected_folded,
            display,
            expected_map,
            typed_shown: RefCell::new(vec![false; typed_len]),
            expected_shown: RefCell::new(vec![false; expected_len]),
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
        let mut pair = TokenPair::default();
        for run in self.runs() {
            self.push_run(&mut pair, &run);
        }
        (pair.typed, pair.expected)
    }

    fn push_run(&self, pair: &mut TokenPair, run: &Run) {
        match run.kind {
            RunKind::Same => self.push_same(pair, run),
            RunKind::TypedOnly => {
                pair.typed
                    .push(Token::bad(self.typed_text(run.typed.clone())));
            }
            RunKind::ExpectedOnly => {
                self.push_expected_only(pair, run);
            }
            RunKind::Changed => {
                pair.typed
                    .push(Token::bad(self.typed_text(run.typed.clone())));
                pair.expected.push(Token::missed(
                    self.expected_text(run.expected.clone()),
                ));
            }
        }
    }

    fn push_same(&self, pair: &mut TokenPair, run: &Run) {
        pair.typed
            .push(Token::good(self.typed_text(run.typed.clone())));
        pair.expected
            .push(Token::good(self.expected_text(run.expected.clone())));
    }

    fn push_expected_only(&self, pair: &mut TokenPair, run: &Run) {
        let missing = run.expected.len();
        pair.typed.push(Token::missed("-".repeat(missing)));
        pair.expected
            .push(Token::missed(self.expected_text(run.expected.clone())));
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
        let alignment = Alignment::new(&self.typed, &self.expected);
        let mut steps = Vec::with_capacity(
            self.typed.len().saturating_add(self.expected.len()),
        );
        let (mut i, mut j) = (self.typed.len(), self.expected.len());
        while i > 0 || j > 0 {
            let (step, next_i, next_j) = alignment.step(i, j);
            steps.push(step);
            i = next_i;
            j = next_j;
        }
        steps.reverse();
        steps
    }
}

struct Alignment<'a> {
    typed: &'a [char],
    expected: &'a [char],
    widths: usize,
    table: Vec<u32>,
}

impl<'a> Alignment<'a> {
    fn new(typed: &'a [char], expected: &'a [char]) -> Self {
        let widths = expected.len().saturating_add(1);
        let mut alignment = Self {
            typed,
            expected,
            widths,
            table: vec![
                0u32;
                typed.len().saturating_add(1).saturating_mul(widths)
            ],
        };
        for (row, typed_char) in typed.iter().enumerate() {
            alignment.fill_row(row, *typed_char);
        }
        alignment
    }

    fn cell(&self, row: usize, column: usize) -> u32 {
        let index = row.saturating_mul(self.widths).saturating_add(column);
        self.table.get(index).copied().unwrap_or(0)
    }

    fn fill_row(&mut self, row: usize, typed_char: char) {
        let values = row_values(self, row, typed_char);
        let widths = self.widths;
        let start = row
            .saturating_add(1)
            .saturating_mul(widths)
            .saturating_add(1);
        self.table
            .iter_mut()
            .skip(start)
            .take(values.len())
            .zip(values)
            .for_each(|(slot, value)| *slot = value);
    }

    fn step(&self, i: usize, j: usize) -> (Step, usize, usize) {
        let previous_typed = i.checked_sub(1);
        let previous_expected = j.checked_sub(1);
        if let (Some(last_typed), Some(last_expected)) =
            (previous_typed, previous_expected)
            && self.typed.get(last_typed) == self.expected.get(last_expected)
        {
            return (Step::Same, last_typed, last_expected);
        }
        match previous_expected {
            Some(last_expected)
                if previous_typed.is_none_or(|last_typed| {
                    self.cell(last_typed, j) <= self.cell(i, last_expected)
                }) =>
            {
                (Step::Expected, i, last_expected)
            }
            _ => (Step::Typed, previous_typed.unwrap_or(0), j),
        }
    }
}

fn row_values(
    alignment: &Alignment<'_>,
    row: usize,
    typed_char: char,
) -> Vec<u32> {
    alignment
        .expected
        .iter()
        .enumerate()
        .map(|(column, expected_char)| {
            if typed_char == *expected_char {
                alignment.cell(row, column).saturating_add(1)
            } else {
                let below = alignment.cell(row.saturating_add(1), column);
                let right = alignment.cell(row, column.saturating_add(1));
                below.max(right)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        CaseMatching, Normalization, Token, TokenKind, Typing, compare,
        strip_expected,
    };

    fn typing(expected: &str) -> Typing {
        Typing {
            normalization: Normalization::Combined,
            case_matching: CaseMatching::Sensitive,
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
        prompt.case_matching = CaseMatching::Insensitive;
        assert_eq!(compare(&prompt, "paris").typed, None);
    }
}
