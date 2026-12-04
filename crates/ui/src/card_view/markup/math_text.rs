//! `MathJax` markup in card text, converted to glyphs a text run can show.

use crate::card_view::content::{MathKind, MathSegment};

/// Anki enables only these two delimiters, so a dollar sign stays text.
const MATH_DELIMITERS: [(&str, &str, MathKind); 2] = [
    ("\\(", "\\)", MathKind::Inline),
    ("\\[", "\\]", MathKind::Block),
];

/// Splits card text into plain runs and `MathJax` expressions.
#[must_use]
pub fn math_segments(input: &str) -> Vec<MathSegment> {
    let mut segments = Vec::new();
    let mut cursor = 0usize;
    while let Some(rest) = input.get(cursor..) {
        let mut found: Option<(usize, &str, &str, MathKind)> = None;
        for (open, close, kind) in MATH_DELIMITERS {
            if let Some(at) = rest.find(open)
                && found.is_none_or(|(earliest, ..)| at < earliest)
            {
                found = Some((at, open, close, kind));
            }
        }
        let Some((at, open, close, kind)) = found else {
            break;
        };
        let start = cursor.saturating_add(at);
        let body_start = start.saturating_add(open.len());
        let Some(body) = input.get(body_start..) else {
            break;
        };
        let Some(end) = body.find(close) else {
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
            kind,
        });
        cursor = body_start.saturating_add(end).saturating_add(close.len());
    }
    push_plain_segment(&mut segments, input.get(cursor..).unwrap_or(""));
    segments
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

/// Converts the common `MathJax` subset to glyphs a native text run can show.
fn display_math(expression: &str) -> String {
    let mut output = String::with_capacity(expression.len());
    let mut cursor = 0usize;
    while let Some(rest) = expression.get(cursor..) {
        if rest.is_empty() {
            break;
        }
        if rest.starts_with('\\') {
            if let Some((length, glyph)) = math_symbol(rest) {
                output.extend(glyph);
                cursor = cursor.saturating_add(length);
                while expression.get(cursor..).is_some_and(|tail| {
                    tail.starts_with(|character: char| {
                        character.is_ascii_whitespace()
                    })
                }) {
                    cursor = cursor.saturating_add(1);
                }
                continue;
            }
            let fraction = ["\\dfrac", "\\tfrac", "\\frac"]
                .into_iter()
                .find(|command| rest.starts_with(command));
            if let Some(command) = fraction {
                cursor = cursor.saturating_add(command.len());
                let (numerator, next) = math_argument(expression, cursor);
                cursor = next;
                let (denominator, next) = math_argument(expression, cursor);
                cursor = next;
                output.push('(');
                output.push_str(&group_part(&numerator));
                output.push('/');
                output.push_str(&group_part(&denominator));
                output.push(')');
                continue;
            }
            if rest.starts_with("\\sqrt") {
                cursor = cursor.saturating_add("\\sqrt".len());
                let (radicand, next) = math_argument(expression, cursor);
                cursor = next;
                output.push('√');
                output.push_str(&group_part(&radicand));
                continue;
            }
            let name = rest
                .get(1..)
                .unwrap_or("")
                .chars()
                .take_while(char::is_ascii_alphabetic)
                .count();
            if styled_command(rest.get(1..name.saturating_add(1)).unwrap_or(""))
            {
                // A font or an operator name draws its argument, so the plain
                // text shows the argument and not the command around it.
                cursor = cursor.saturating_add(name.saturating_add(1));
                let (body, next) = math_argument(expression, cursor);
                cursor = next;
                output.push_str(&body);
                continue;
            }
            let unknown = rest.get(..name.saturating_add(1)).unwrap_or(rest);
            output.push_str(unknown);
            cursor = cursor.saturating_add(unknown.len());
            if expression
                .get(cursor..)
                .is_some_and(|tail| tail.starts_with('{'))
            {
                let (group, next) = raw_group(expression, cursor);
                output.push_str(&group);
                cursor = next;
            }
            continue;
        }
        if rest.starts_with('{') {
            let (group, next) =
                math_group(expression, cursor.saturating_add(1));
            cursor = next;
            output.push_str(&group);
            continue;
        }
        if rest.starts_with('^') || rest.starts_with('_') {
            let superscript = rest.starts_with('^');
            let after = cursor.saturating_add(1);
            let grouped = expression
                .get(after..)
                .is_some_and(|tail| tail.starts_with('{'));
            let (token, next) = math_argument(expression, after);
            cursor = next;
            if let Some(script) = script_glyph(&token, superscript) {
                output.push_str(&script);
            } else {
                output.push(if superscript { '^' } else { '_' });
                if grouped {
                    output.push('(');
                    output.push_str(&token);
                    output.push(')');
                } else {
                    output.push_str(&token);
                }
            }
            continue;
        }
        let Some(character) = rest.chars().next() else {
            break;
        };
        output.push(character);
        cursor = cursor.saturating_add(character.len_utf8());
    }
    output
}

/// Keeps slash fractions and radicals unambiguous for compound operands.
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

/// Reads a braced group or the next single token as a math argument.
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

/// Copies a braced group verbatim, including its braces.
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
        } else if rest.starts_with('}') {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                let end = cursor.saturating_add(1);
                return (input.get(start..end).unwrap_or("").to_owned(), end);
            }
        }
        let Some(character) = rest.chars().next() else {
            break;
        };
        cursor = cursor.saturating_add(character.len_utf8());
    }
    (input.get(start..).unwrap_or("").to_owned(), input.len())
}

/// Reads one brace-balanced group and renders its contents.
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
        } else if rest.starts_with('}') {
            if depth == 0 {
                let group = input.get(start..cursor).unwrap_or("");
                return (display_math(group), cursor.saturating_add(1));
            }
            depth = depth.saturating_sub(1);
        }
        let Some(character) = rest.chars().next() else {
            break;
        };
        cursor = cursor.saturating_add(character.len_utf8());
    }
    (display_math(input.get(start..).unwrap_or("")), input.len())
}

/// Reads a command or a single character used as a script.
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

/// The character `MathJax` draws for the command at the start of `input`, and
/// the bytes the command takes.
///
/// The table is the same one the renderer draws from, so a field's plain text
/// and its typeset picture describe the same formula.
fn math_symbol(input: &str) -> Option<(usize, Option<char>)> {
    /// Spacing and layout, which no single character stands for.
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
        // `\left.` and `\right.` draw nothing, so the dot is not text.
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

/// The first command of `table` that starts `input`, where a control word only
/// ends at a character that cannot continue it.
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

/// Whether a command draws its argument, leaving only the argument to show.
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

/// Converts scripts into Unicode where the alphabet has matching glyphs.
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
    fn inline_math_uses_anki_delimiters() {
        let segments = math_segments("Area \\(\\pi r^2\\) here");
        assert_eq!(segments.len(), 3);
        assert_eq!(segments[0].text, "Area ");
        assert_eq!(segments[0].kind, MathKind::Text);
        assert_eq!(segments[1].text, "πr²");
        assert_eq!(segments[1].kind, MathKind::Inline);
        assert_eq!(segments[2].text, " here");
    }

    #[test]
    fn display_math_stays_on_its_own_span() {
        let segments = math_segments("\\[\\frac{a}{b}\\]");
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].text, "(a/b)");
        assert_eq!(segments[0].kind, MathKind::Block);
    }

    #[test]
    fn incomplete_math_stays_visible() {
        let segments = math_segments("\\(x + y");
        let text = segments
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<String>();
        assert_eq!(text, "\\(x + y");
        assert!(
            segments
                .iter()
                .all(|segment| segment.kind == MathKind::Text)
        );
    }

    #[test]
    fn layout_commands_draw_nothing_of_their_own() {
        for (source, expected) in [
            ("\\(\\left( \\frac{a}{b} \\right)\\)", "((a/b))"),
            ("\\(\\left. \\frac{a}{b} \\right|\\)", "(a/b)|"),
            ("\\(\\bigl[ x \\bigr]\\)", "[x]"),
            ("\\(a\\,b\\)", "ab"),
            ("\\(a\\;b\\)", "ab"),
        ] {
            let segments = math_segments(source);
            let drawn = segments[0].text.replace(' ', "");
            assert_eq!(drawn, expected, "{source}");
            assert!(!drawn.contains('\\'), "{source} keeps a command");
        }
    }

    #[test]
    fn common_math_renders_as_unicode() {
        let segments = math_segments("\\(\\sqrt{x_1} \\leq \\alpha_{n}\\)");
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].text, "√x₁ ≤αₙ");
    }

    #[test]
    fn a_styled_argument_shows_its_argument() {
        for (source, expected) in [
            ("\\(\\operatorname{sin} x\\)", "sin x"),
            ("\\(\\text{bold}\\)", "bold"),
            ("\\(\\textbf{bold}\\)", "bold"),
            ("\\(\\mathbb{R}\\)", "R"),
            ("\\(\\mathrm{d}x\\)", "dx"),
        ] {
            let segments = math_segments(source);
            assert_eq!(segments.len(), 1, "{source}");
            assert_eq!(segments[0].text, expected, "{source}");
        }
    }

    #[test]
    fn a_command_mathjax_does_not_draw_stays_readable() {
        let segments = math_segments("\\(\\notacommand{x}\\)");
        assert_eq!(segments[0].text, "\\notacommand{x}");
    }

    #[test]
    fn fraction_keeps_compound_parts_grouped() {
        let segments = math_segments("\\(\\frac{a+b}{c}\\)");
        assert_eq!(segments[0].text, "((a+b)/c)");
    }

    #[test]
    fn a_later_pair_survives_an_unclosed_opener() {
        let segments = math_segments("a \\(b \\[x^2\\]");
        let texts = segments
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(texts, ["a \\(", "b ", "x²"]);
    }

    #[test]
    fn compound_radicals_keep_their_scope() {
        let segments = math_segments("\\(\\sqrt{x+1}\\)");
        assert_eq!(segments[0].text, "√(x+1)");
        let segments = math_segments("\\(\\sqrt{x_1}\\)");
        assert_eq!(segments[0].text, "√x₁");
    }

    #[test]
    fn unsupported_grouped_scripts_keep_grouping() {
        let segments = math_segments("\\(x^{a+b}\\)");
        assert_eq!(segments[0].text, "x^(a+b)");
    }

    #[test]
    fn whitespace_before_math_arguments_is_skipped() {
        let segments = math_segments("\\(\\frac {a}{b}\\)");
        assert_eq!(segments[0].text, "(a/b)");
    }

    #[test]
    fn a_group_ends_at_its_own_brace() {
        let segments = math_segments("\\(\\notacommand{sin} x^2 + \\alpha\\)");
        assert_eq!(segments[0].text, "\\notacommand{sin} x² + α");
    }

    #[test]
    fn math_source_is_kept_for_typesetting() {
        let segments = math_segments("\\(\\mathbb{x} \\subseteq\\)");
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].source, "\\mathbb{x} \\subseteq");
        assert_eq!(segments[0].kind, MathKind::Inline);
        assert_eq!(math_segments("plain text")[0].source, "");
    }
}
