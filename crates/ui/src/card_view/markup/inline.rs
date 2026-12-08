//! Inline markup: hidden elements, tags, colors, entities, and line breaks.

use rune::Color;

use crate::card_view::content::TextRun;
use crate::theme::parse_hex_color;

const HIDDEN_TAGS: [(&str, &str); 3] = [
    ("<script", "</script>"),
    ("<style", "</style>"),
    ("<button", "</button>"),
];

pub(super) fn hidden_at(
    rest: &str,
) -> Option<(usize, &'static str, &'static str)> {
    HIDDEN_TAGS
        .into_iter()
        .filter_map(|(opening, closing)| {
            rest.find(opening).map(|at| (at, opening, closing))
        })
        .min_by_key(|(at, _, _)| *at)
}

/// Whether `tag` opens or closes an anchor, as `Some(true)` for a close.
fn anchor_tag(tag: &str) -> Option<bool> {
    let (closing, rest) = tag
        .strip_prefix("</a")
        .map(|rest| (true, rest))
        .or_else(|| tag.strip_prefix("<a").map(|rest| (false, rest)))?;
    (rest.is_empty()
        || rest.starts_with(|character: char| {
            character == '>' || character.is_whitespace()
        }))
    .then_some(closing)
}

/// `href` as the address a press opens, when the system can open it. An
/// anchor naming another scheme, or the `#` Anki's hint buttons use, stays
/// plain text.
fn openable(href: &str) -> Option<String> {
    let href = decode_entities(href.trim());
    let lower = href.to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
        .then_some(href)
}

fn hidden_closing_at_start(rest: &str) -> Option<&'static str> {
    HIDDEN_TAGS.iter().find_map(|(opening, closing)| {
        rest.starts_with(opening).then_some(*closing)
    })
}

/// Converts supported markup to colored text runs.
#[must_use]
pub fn styled_text(input: &str) -> Vec<TextRun> {
    let mut runs = Vec::new();
    let mut style = Style::default();
    let mut stack = Vec::new();
    let mut cursor = 0usize;
    while let Some(rest) = input.get(cursor..) {
        if let Some(closing) = hidden_closing_at_start(rest) {
            if let Some(end) = rest.find(closing) {
                cursor =
                    cursor.saturating_add(end).saturating_add(closing.len());
            } else {
                break;
            }
            continue;
        }
        // Anki hides the sound tag; the media row stands in for it.
        if rest.starts_with("[sound:")
            && let Some(end) = rest.find(']')
        {
            cursor = cursor.saturating_add(end).saturating_add(1);
            continue;
        }
        if rest.starts_with("<code")
            && let Some(tag_end) = rest.find('>')
        {
            let body_start = tag_end.saturating_add(1);
            if let Some(end) =
                rest.get(body_start..).and_then(|tail| tail.find("</code>"))
            {
                let body = rest
                    .get(body_start..body_start.saturating_add(end))
                    .unwrap_or("");
                push_text(&mut runs, body, &style, true);
                cursor = cursor
                    .saturating_add(body_start)
                    .saturating_add(end)
                    .saturating_add("</code>".len());
                continue;
            }
        }
        if rest.starts_with('`')
            && let Some(end) = rest.get(1..).and_then(|tail| tail.find('`'))
        {
            push_text(
                &mut runs,
                rest.get(1..end.saturating_add(1)).unwrap_or(""),
                &style,
                true,
            );
            cursor = cursor.saturating_add(end).saturating_add(2);
            continue;
        }
        if rest.starts_with('<')
            && rest
                .get(1..)
                .and_then(|tail| tail.chars().next())
                .is_some_and(|character| {
                    character.is_ascii_alphabetic()
                        || matches!(character, '/' | '!' | '?')
                })
            && let Some(end) = rest.find('>')
        {
            let tag_end = end.saturating_add(1);
            let tag = rest.get(..tag_end).unwrap_or("");
            if tag.starts_with("<br")
                || tag.starts_with("<hr")
                || tag.starts_with("</div")
                || tag.starts_with("</p")
            {
                push_text(&mut runs, "\n", &style, false);
            }
            let lower = tag.to_ascii_lowercase();
            let anchor = anchor_tag(&lower);
            if lower.starts_with("</span")
                || lower.starts_with("</font")
                || anchor == Some(true)
            {
                if let Some(previous) = stack.pop() {
                    style = previous;
                }
            } else if lower.starts_with("<span")
                || lower.starts_with("<font")
                || anchor == Some(false)
            {
                stack.push(style.clone());
                style = style_from_tag(tag, &lower, &style);
                if anchor == Some(false) {
                    style.link =
                        attribute(tag, &lower, "href").and_then(openable);
                }
            }
            cursor = cursor.saturating_add(tag_end);
            continue;
        }
        let Some(character) = rest.chars().next() else {
            break;
        };
        let mut encoded = [0u8; 4];
        push_text(
            &mut runs,
            character.encode_utf8(&mut encoded),
            &style,
            false,
        );
        cursor = cursor.saturating_add(character.len_utf8());
    }
    for run in &mut runs {
        run.text = decode_entities(&run.text);
    }
    runs
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Style {
    foreground: Option<Color>,
    background: Option<Color>,
    link: Option<String>,
}

fn push_text(runs: &mut Vec<TextRun>, text: &str, style: &Style, code: bool) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last.foreground == style.foreground
        && last.background == style.background
        && last.link == style.link
        && last.code == code
    {
        last.text.push_str(text);
    } else {
        runs.push(TextRun {
            text: text.to_owned(),
            foreground: style.foreground,
            background: style.background,
            math: false,
            code,
            link: style.link.clone(),
            ..Default::default()
        });
    }
}

/// Reads the two CSS properties the card color picker writes.
fn style_from_tag(tag: &str, lower: &str, parent: &Style) -> Style {
    let mut style = parent.clone();
    if let Some(declarations) = attribute(tag, lower, "style") {
        for declaration in declarations.split(';') {
            let Some((property, value)) = declaration.split_once(':') else {
                continue;
            };
            match property.trim() {
                "color" => {
                    style.foreground = css_color(value, parent.foreground);
                }
                "background-color" | "background" => {
                    style.background = css_color(value, parent.background);
                }
                _ => {}
            }
        }
    }
    if let Some(value) = attribute(tag, lower, "color") {
        style.foreground = css_color(value, parent.foreground);
    }
    style
}

fn attribute<'a>(tag: &'a str, lower: &str, name: &str) -> Option<&'a str> {
    let marker = format!("{name}=");
    let at = lower.find(&marker)?;
    let tail = tag.get(at.saturating_add(marker.len())..)?;
    let quote = tail.chars().next()?;
    if quote == '"' || quote == '\'' {
        let rest = tail.get(1..)?;
        let end = rest.find(quote)?;
        rest.get(..end)
    } else {
        tail.split(|c: char| c.is_whitespace() || c == '>').next()
    }
}

fn css_color(value: &str, inherited: Option<Color>) -> Option<Color> {
    let value = value.trim().to_ascii_lowercase();
    match value.as_str() {
        "inherit" | "initial" | "unset" => inherited,
        "transparent" => None,
        _ => parse_hex_color(&value),
    }
}

/// Converts the supported markup subset to plain text with line breaks.
#[must_use]
pub fn strip_tags(input: &str) -> String {
    let text = styled_text(input)
        .iter()
        .map(|run| run.text.as_str())
        .collect::<String>();
    normalize_newlines(&text)
}

/// Decodes the HTML entities Anki fields use for displayed characters.
pub fn decode_entities(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0usize;
    while let Some(rest) = input.get(cursor..) {
        let Some(at) = rest.find('&') else {
            output.push_str(rest);
            break;
        };
        output.push_str(rest.get(..at).unwrap_or(""));
        cursor = cursor.saturating_add(at).saturating_add(1);
        let tail = input.get(cursor..).unwrap_or("");
        let Some(end) = tail.find(';').filter(|end| *end <= 10) else {
            output.push('&');
            continue;
        };
        let entity = tail.get(..end).unwrap_or("");
        if let Some(decoded) = decode_entity(entity) {
            output.push_str(&decoded);
            cursor = cursor.saturating_add(end).saturating_add(1);
        } else {
            output.push('&');
        }
    }
    output
}

fn decode_entity(entity: &str) -> Option<String> {
    match entity {
        "amp" => return Some(String::from("&")),
        "lt" => return Some(String::from("<")),
        "gt" => return Some(String::from(">")),
        "quot" => return Some(String::from("\"")),
        "apos" | "#39" => return Some(String::from("'")),
        "nbsp" => return Some(String::from(" ")),
        _ => {}
    }
    let digits = entity.strip_prefix('#')?;
    let code = digits.strip_prefix(['x', 'X']).map_or_else(
        || digits.parse::<u32>().ok(),
        |hex| u32::from_str_radix(hex, 16).ok(),
    )?;
    char::from_u32(code).map(String::from)
}

pub fn normalize_newlines(text: &str) -> String {
    let mut lines = text
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty());
    let mut result = lines.next().unwrap_or("").to_owned();
    for line in lines {
        result.push('\n');
        result.push_str(line);
    }
    result.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::strip_tags;
    use super::styled_text;

    #[test]
    fn strip_tags_keeps_math_inequalities() {
        assert_eq!(strip_tags("x \\(a < b\\) y"), "x \\(a < b\\) y");
    }

    #[test]
    fn strip_tags_hides_sound_tags_the_way_anki_does() {
        assert_eq!(
            strip_tags("[sound:beep.mp3] what does this card sound like?"),
            "what does this card sound like?",
            "the media row stands in for the tag"
        );
        assert_eq!(strip_tags("plain words"), "plain words");
    }

    #[test]
    fn an_anchor_without_an_openable_address_stays_plain() {
        let runs = styled_text(
            r##"<a href="#" onclick="reveal()">Show hint</a> <a href="https://a.test/?a=1&amp;b=2">A</a>"##,
        );
        assert_eq!(
            runs.iter()
                .map(|run| (run.text.as_str(), run.link.as_deref()))
                .collect::<Vec<_>>(),
            [("Show hint ", None), ("A", Some("https://a.test/?a=1&b=2")),]
        );
    }

    #[test]
    fn strip_tags_removes_html_formatting_inside_math() {
        assert_eq!(strip_tags("\\(x<b>+y</b>\\)"), "\\(x+y\\)");
    }
}
