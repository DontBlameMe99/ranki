use std::mem;

use crate::card_view::content::{MathKind, MathSegment};

const MATH_DELIMITERS: [(&str, &str, MathKind); 5] = [
    ("\\(", "\\)", MathKind::Inline),
    ("\\[", "\\]", MathKind::Block),
    ("[latex]", "[/latex]", MathKind::Inline),
    ("[$]", "[/$]", MathKind::Inline),
    ("[$$]", "[/$$]", MathKind::Block),
];

struct Delimiter<'a> {
    at: usize,
    index: usize,
    open: &'a str,
    close: &'a str,
    kind: MathKind,
}

#[must_use]
pub fn math_segments(input: &str) -> Vec<MathSegment> {
    let lower_input = input.to_ascii_lowercase();
    let mut exhausted = [false; MATH_DELIMITERS.len()];
    let mut segments = Vec::new();
    let mut cursor = 0usize;
    while input.get(cursor..).is_some() {
        let lower = lower_input.get(cursor..).unwrap_or("");
        let Some(found) = next_delimiter(lower, &exhausted) else {
            break;
        };
        let start = cursor.saturating_add(found.at);
        let body_start = start.saturating_add(found.open.len());
        let Some(body) = input.get(body_start..) else {
            break;
        };
        let lower_body = lower_input.get(body_start..).unwrap_or("");
        let Some(end) = lower_body.find(found.close) else {
            exhaust(&mut exhausted, found.index);
            push_plain_segment(
                &mut segments,
                input.get(cursor..body_start).unwrap_or(""),
            );
            cursor = body_start;
            continue;
        };
        push_plain_segment(
            &mut segments,
            input.get(cursor..start).unwrap_or(""),
        );
        let expression = body.get(..end).unwrap_or("");
        segments.push(MathSegment {
            text: display_math(expression),
            source: expression.to_owned(),
            kind: found.kind,
        });
        cursor = body_start
            .saturating_add(end)
            .saturating_add(found.close.len());
    }
    push_plain_segment(&mut segments, input.get(cursor..).unwrap_or(""));
    segments
}

fn next_delimiter<'a>(
    lower: &str,
    exhausted: &[bool],
) -> Option<Delimiter<'a>> {
    MATH_DELIMITERS
        .iter()
        .enumerate()
        .filter(|(index, _)| !exhausted.get(*index).copied().unwrap_or(false))
        .filter_map(|(index, (open, close, kind))| {
            lower.find(open).map(|at| Delimiter {
                at,
                index,
                open,
                close,
                kind: *kind,
            })
        })
        .min_by_key(|found| found.at)
}

fn exhaust(exhausted: &mut [bool], index: usize) {
    if let Some(slot) = exhausted.get_mut(index) {
        *slot = true;
    }
}

fn push_plain_segment(segments: &mut Vec<MathSegment>, text: &str) {
    if !text.is_empty() {
        segments.push(MathSegment {
            text: text.to_owned(),
            source: String::new(),
            kind: MathKind::Text,
        });
    }
}
fn starts_space(rest: &str) -> bool {
    rest.starts_with(char::is_whitespace)
}

fn display_math(expression: &str) -> String {
    let mut writer = MathWriter::new(expression);
    writer.run()
}

struct MathWriter<'a> {
    expression: &'a str,
    cursor: usize,
    output: String,
}

impl<'a> MathWriter<'a> {
    fn new(expression: &'a str) -> Self {
        Self {
            expression,
            cursor: 0,
            output: String::with_capacity(expression.len()),
        }
    }

    fn run(&mut self) -> String {
        while self.step() {}
        mem::take(&mut self.output)
    }

    fn step(&mut self) -> bool {
        let Some(rest) = self.expression.get(self.cursor..) else {
            return false;
        };
        if rest.is_empty() {
            return false;
        }
        if rest.starts_with('\\') {
            self.write_command(rest);
            return true;
        }
        if self.write_braced(rest) {
            return true;
        }
        if self.write_script(rest) {
            return true;
        }
        let Some(character) = rest.chars().next() else {
            return false;
        };
        self.output.push(character);
        self.advance(character.len_utf8());
        true
    }

    const fn advance(&mut self, length: usize) {
        self.cursor = self.cursor.saturating_add(length);
    }

    fn skip_whitespace(&mut self) {
        while self.expression.get(self.cursor..).is_some_and(starts_space) {
            self.advance(1);
        }
    }

    fn write_command(&mut self, rest: &'a str) {
        let expression = self.expression;
        if let Some((length, glyph)) = math_symbol(rest) {
            self.output.extend(glyph);
            self.advance(length);
            self.skip_whitespace();
            return;
        }
        if self.write_fraction(rest) {
            return;
        }
        if rest.starts_with("\\sqrt") {
            self.advance("\\sqrt".len());
            let (radicand, next) = math_argument(expression, self.cursor);
            self.cursor = next;
            self.output.push('√');
            self.output.push_str(&group_part(&radicand));
            return;
        }
        let name = rest
            .get(1..)
            .unwrap_or("")
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .count();
        if styled_command(rest.get(1..name.saturating_add(1)).unwrap_or("")) {
            self.advance(name.saturating_add(1));
            let (body, next) = math_argument(expression, self.cursor);
            self.cursor = next;
            self.output.push_str(&body);
            return;
        }
        let unknown = rest.get(..name.saturating_add(1)).unwrap_or(rest);
        self.output.push_str(unknown);
        self.advance(unknown.len());
        if expression
            .get(self.cursor..)
            .is_some_and(|tail| tail.starts_with('{'))
        {
            let (group, next) = raw_group(expression, self.cursor);
            self.output.push_str(&group);
            self.cursor = next;
        }
    }

    fn write_fraction(&mut self, rest: &str) -> bool {
        let fraction = ["\\dfrac", "\\tfrac", "\\frac"]
            .into_iter()
            .find(|command| rest.starts_with(command));
        let Some(command) = fraction else {
            return false;
        };
        self.advance(command.len());
        let (numerator, next) = math_argument(self.expression, self.cursor);
        self.cursor = next;
        let (denominator, next) = math_argument(self.expression, self.cursor);
        self.cursor = next;
        self.output.push('(');
        self.output.push_str(&group_part(&numerator));
        self.output.push('/');
        self.output.push_str(&group_part(&denominator));
        self.output.push(')');
        true
    }

    fn write_braced(&mut self, rest: &str) -> bool {
        if !rest.starts_with('{') {
            return false;
        }
        let (group, next) =
            math_group(self.expression, self.cursor.saturating_add(1));
        self.cursor = next;
        self.output.push_str(&group);
        true
    }

    fn write_script(&mut self, rest: &str) -> bool {
        if !(rest.starts_with('^') || rest.starts_with('_')) {
            return false;
        }
        let superscript = rest.starts_with('^');
        let after = self.cursor.saturating_add(1);
        let grouped = self
            .expression
            .get(after..)
            .is_some_and(|tail| tail.starts_with('{'));
        let (token, next) = math_argument(self.expression, after);
        self.cursor = next;
        if let Some(script) = script_glyph(&token, superscript) {
            self.output.push_str(&script);
            return true;
        }
        self.output.push(if superscript { '^' } else { '_' });
        if grouped {
            self.output.push('(');
            self.output.push_str(&token);
            self.output.push(')');
        } else {
            self.output.push_str(&token);
        }
        true
    }
}

fn group_part(text: &str) -> String {
    let compound = text.chars().any(|character| {
        character.is_whitespace()
            || matches!(character, '+' | '-' | '=' | '/' | '×' | '÷')
    });
    if compound {
        format!("({text})")
    } else {
        text.to_owned()
    }
}

fn math_argument(input: &str, start: usize) -> (String, usize) {
    let mut cursor = start;
    while input.get(cursor..).is_some_and(|rest| {
        rest.starts_with(|character: char| character.is_ascii_whitespace())
    }) {
        cursor = cursor.saturating_add(1);
    }
    if input
        .get(cursor..)
        .is_some_and(|rest| rest.starts_with('{'))
    {
        math_group(input, cursor.saturating_add(1))
    } else {
        let (token, next) = math_token(input, cursor);
        (display_math(&token), next)
    }
}

fn raw_group(input: &str, start: usize) -> (String, usize) {
    let mut depth = 0usize;
    let mut cursor = start;
    while let Some(rest) = input.get(cursor..) {
        if rest.is_empty() {
            break;
        }
        if rest.starts_with('\\') {
            cursor = cursor.saturating_add(1);
        }
        if rest.starts_with('{') {
            depth = depth.saturating_add(1);
        }
        let closes = rest.starts_with('}');
        if closes {
            depth = depth.saturating_sub(1);
        }
        if closes && depth == 0 {
            let end = cursor.saturating_add(1);
            return (input.get(start..end).unwrap_or("").to_owned(), end);
        }
        let Some(character) = rest.chars().next() else {
            break;
        };
        cursor = cursor.saturating_add(character.len_utf8());
    }
    (input.get(start..).unwrap_or("").to_owned(), input.len())
}

fn math_group(input: &str, start: usize) -> (String, usize) {
    let mut depth = 0usize;
    let mut cursor = start;
    while let Some(rest) = input.get(cursor..) {
        if rest.is_empty() {
            break;
        }
        if rest.starts_with('\\') {
            cursor = cursor.saturating_add(1);
            continue;
        }
        if rest.starts_with('{') {
            depth = depth.saturating_add(1);
        }
        let closes = rest.starts_with('}');
        if closes && depth == 0 {
            let group = input.get(start..cursor).unwrap_or("");
            return (display_math(group), cursor.saturating_add(1));
        }
        if closes {
            depth = depth.saturating_sub(1);
        }
        let Some(character) = rest.chars().next() else {
            break;
        };
        cursor = cursor.saturating_add(character.len_utf8());
    }
    (display_math(input.get(start..).unwrap_or("")), input.len())
}

fn math_token(input: &str, start: usize) -> (String, usize) {
    let Some(rest) = input.get(start..) else {
        return (String::new(), input.len());
    };
    if rest.starts_with('\\') {
        let length = rest
            .get(1..)
            .unwrap_or("")
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .count()
            .saturating_add(1);
        let token = rest.get(..length).unwrap_or(rest);
        return (token.to_owned(), start.saturating_add(token.len()));
    }
    let Some(character) = rest.chars().next() else {
        return (String::new(), input.len());
    };
    (
        character.to_string(),
        start.saturating_add(character.len_utf8()),
    )
}

fn math_symbol(input: &str) -> Option<(usize, Option<char>)> {
    const LAYOUT: &[(&str, &str)] = &[
        ("\\nobreakspace", " "),
        ("\\negthickspace", ""),
        ("\\negmedspace", ""),
        ("\\negthinspace", ""),
        ("\\thickspace", ""),
        ("\\medspace", ""),
        ("\\thinspace", ""),
        ("\\qquad", "  "),
        ("\\quad", " "),
        ("\\space", " "),
        ("\\enspace", " "),
        ("\\bmod", " mod "),
        ("\\mod", " mod "),
        ("\\middle", ""),
        ("\\right", ""),
        ("\\left", ""),
        ("\\Biggl", ""),
        ("\\Biggr", ""),
        ("\\biggl", ""),
        ("\\biggr", ""),
        ("\\Bigl", ""),
        ("\\Bigr", ""),
        ("\\bigl", ""),
        ("\\bigr", ""),
        ("\\Bigg", ""),
        ("\\bigg", ""),
        ("\\Big", ""),
        ("\\big", ""),
        ("\\,", ""),
        ("\\;", ""),
        ("\\:", ""),
        ("\\!", ""),
        ("\\ ", " "),
    ];
    if let Some((command, gap)) = layout_command(input, LAYOUT) {
        let mut length = command.len();
        if matches!(command, "\\left" | "\\right")
            && input
                .get(length..)
                .is_some_and(|rest| rest.starts_with('.'))
        {
            length = length.saturating_add(1);
        }
        return Some((length, gap.chars().next()));
    }
    let letters = input
        .get(1..)
        .unwrap_or("")
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .count();
    if letters == 0 {
        return None;
    }
    let name = input.get(1..letters.saturating_add(1))?;
    Some((
        letters.saturating_add(1),
        Some(ranki_math::mathjax_glyph(name)?),
    ))
}

fn layout_command<'a>(
    input: &str,
    table: &'a [(&'a str, &'a str)],
) -> Option<(&'a str, &'a str)> {
    table.iter().copied().find(|(command, _)| {
        if !input.starts_with(command) {
            return false;
        }
        let word = command
            .chars()
            .last()
            .is_some_and(|character| character.is_ascii_alphabetic());
        let next = input
            .get(command.len()..)
            .and_then(|tail| tail.chars().next());
        !word || !next.is_some_and(|character| character.is_ascii_alphabetic())
    })
}

fn styled_command(name: &str) -> bool {
    const STYLED: &[&str] = &[
        "mathbb",
        "mathrm",
        "mathbf",
        "mathit",
        "mathcal",
        "mathfrak",
        "mathscr",
        "mathsf",
        "mathtt",
        "boldsymbol",
        "bm",
        "operatorname",
        "text",
        "textnormal",
        "textup",
        "textbf",
        "textit",
        "texttt",
        "textsf",
        "textrm",
        "mbox",
        "hbox",
    ];
    STYLED.contains(&name)
}

fn script_glyph(token: &str, superscript: bool) -> Option<String> {
    let digit = if superscript {
        "⁰¹²³⁴⁵⁶⁷⁸⁹"
    } else {
        "₀₁₂₃₄₅₆₇₈₉"
    };
    let mut output = String::with_capacity(token.len());
    for character in token.chars() {
        let glyph = match (character, superscript) {
            ('0'..='9', _) => character
                .to_digit(10)
                .and_then(|value| usize::try_from(value).ok())
                .and_then(|index| digit.chars().nth(index))
                .unwrap_or(character),
            ('+', true) => '⁺',
            ('+', false) => '₊',
            ('-', true) => '⁻',
            ('-', false) => '₋',
            ('=', true) => '⁼',
            ('=', false) => '₌',
            ('(', true) => '⁽',
            ('(', false) => '₍',
            (')', true) => '⁾',
            (')', false) => '₎',
            ('n', false) => 'ₙ',
            ('i', false) => 'ᵢ',
            ('j', false) => 'ⱼ',
            ('n', true) => 'ⁿ',
            ('i', true) => 'ⁱ',
            (other, _) => other,
        };
        if glyph == character && !character.is_ascii_digit() {
            return None;
        }
        output.push(glyph);
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::math_segments;
    use crate::card_view::content::MathKind;

    #[test]
    fn legacy_bracket_latex_becomes_math() {
        for (input, kind) in [
            ("a [latex]x^2[/latex] b", MathKind::Inline),
            ("a [$]x^2[/$] b", MathKind::Inline),
            ("a [$$]x^2[/$$] b", MathKind::Block),
        ] {
            let segments = math_segments(input);
            let math: Vec<_> = segments
                .iter()
                .filter(|segment| segment.kind != MathKind::Text)
                .collect();
            assert_eq!(math.len(), 1, "{input}");
            assert_eq!(math[0].kind, kind, "{input}");
            assert_eq!(math[0].source, "x^2", "{input}");
            assert!(math[0].text.contains('x'), "{input}");
        }
    }
}
