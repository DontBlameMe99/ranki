//! Inline markup: hidden elements, tags, colors, entities, and line breaks.

use rune::Color;

use crate::card_view::content::TextRun;
use crate::theme::parse_hex_color;

const HIDDEN_TAGS: [(&str, &str); 2] = [
    ("<script", "</script>"),
    ("<style", "</style>"),
    // Button labels stay as inert text. A button does nothing here, and
    // its label is safer visible than gone.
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
    // Inside an element hidden with `display: none`: its name and depth.
    let mut hidden: Option<(String, usize)> = None;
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
        if hidden.is_some() {
            if rest.starts_with('<')
                && let Some(end) = rest.find('>')
            {
                let tag = rest.get(..end.saturating_add(1)).unwrap_or("");
                let lower_tag = tag.to_ascii_lowercase();
                let (name, closing) = tag_name(&lower_tag);
                if let Some((hidden_name, depth)) = &mut hidden
                    && name == hidden_name.as_str()
                    && !tag.ends_with("/>")
                {
                    if closing {
                        *depth = depth.saturating_sub(1);
                        if *depth == 0 {
                            hidden = None;
                        }
                    } else {
                        *depth = depth.saturating_add(1);
                    }
                }
                cursor = cursor.saturating_add(end).saturating_add(1);
            } else {
                let character = rest.chars().next().unwrap_or_default();
                cursor = cursor.saturating_add(character.len_utf8().max(1));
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
            let lower_tag = tag.to_ascii_lowercase();
            let (tag_element, tag_closing) = tag_name(&lower_tag);
            if !tag_closing
                && !is_void_element(tag_element)
                && !tag.ends_with("/>")
                && hides_element(tag, &lower_tag)
            {
                hidden = Some((tag_element.to_owned(), 1));
                cursor = cursor.saturating_add(tag_end);
                continue;
            }
            if tag.starts_with("<br")
                || tag.starts_with("<hr")
                || tag.starts_with("</div")
                || tag.starts_with("</p")
            {
                push_text(&mut runs, "\n", &style, false);
            }
            let lower = tag.to_ascii_lowercase();
            let anchor = anchor_tag(&lower);
            let formatting = matches!(
                tag_element,
                "b" | "strong" | "i" | "em" | "u" | "s" | "del" | "strike"
            );
            if lower.starts_with("</span")
                || lower.starts_with("</font")
                || anchor == Some(true)
                || (tag_closing && formatting)
            {
                if let Some(previous) = stack.pop() {
                    style = previous;
                }
            } else if lower.starts_with("<span")
                || lower.starts_with("<font")
                || anchor == Some(false)
                || formatting
            {
                stack.push(style.clone());
                style = style_from_tag(tag, &lower, &style);
                match tag_element {
                    "b" | "strong" => style.bold = true,
                    "i" | "em" => style.italic = true,
                    "u" => style.underline = true,
                    "s" | "del" | "strike" => style.strikethrough = true,
                    _ => {}
                }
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
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    cloze_active: bool,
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
        && last.bold == style.bold
        && last.italic == style.italic
        && last.underline == style.underline
        && last.strikethrough == style.strikethrough
        && last.cloze_active == style.cloze_active
    {
        last.text.push_str(text);
    } else {
        runs.push(TextRun {
            text: text.to_owned(),
            foreground: style.foreground,
            background: style.background,
            math: false,
            code,
            bold: style.bold,
            italic: style.italic,
            underline: style.underline,
            strikethrough: style.strikethrough,
            cloze_active: style.cloze_active,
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
                "font-weight" => {
                    style.bold = font_weight_bold(value);
                }
                "font-style" => {
                    let value = value.trim();
                    style.italic = value.eq_ignore_ascii_case("italic")
                        || value.eq_ignore_ascii_case("oblique");
                }
                "text-decoration" | "text-decoration-line" => {
                    let value = value.trim().to_ascii_lowercase();
                    style.underline = value.contains("underline");
                    style.strikethrough = value.contains("line-through");
                }
                _ => {}
            }
        }
    }
    if let Some(classes) = attribute(tag, lower, "class") {
        style.cloze_active = style.cloze_active
            || classes
                .split_whitespace()
                .any(|class| class.eq_ignore_ascii_case("cloze"));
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

fn font_weight_bold(value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    matches!(value.as_str(), "bold" | "bolder")
        || value.parse::<u32>().is_ok_and(|weight| weight >= 600)
}

/// The element name and closing flag of a lowercased tag.
pub(in crate::card_view) fn tag_name(lower: &str) -> (&str, bool) {
    let closing = lower.starts_with("</");
    let rest = lower
        .strip_prefix("</")
        .or_else(|| lower.strip_prefix('<'))
        .unwrap_or(lower);
    let name = rest
        .split(|character: char| {
            character == '>' || character == '/' || character.is_whitespace()
        })
        .next()
        .unwrap_or("");
    (name, closing)
}

/// Whether a tag hides itself with an inline `display: none`.
pub(in crate::card_view) fn hides_element(tag: &str, lower: &str) -> bool {
    attribute(tag, lower, "style").is_some_and(|declarations| {
        declarations.split(';').any(|declaration| {
            declaration
                .split_once(':')
                .is_some_and(|(property, value)| {
                    let value = value.trim();
                    let value = value
                        .strip_suffix("!important")
                        .map_or(value, str::trim_end);
                    property.trim().eq_ignore_ascii_case("display")
                        && value.eq_ignore_ascii_case("none")
                })
        })
    })
}

/// Whether a tag name is a void element with no closing tag or content.
pub(in crate::card_view) fn is_void_element(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "source"
            | "track"
            | "wbr"
    )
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
    if let Some(named) = ranki_storage::named_entity(entity) {
        return Some(named.to_owned());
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
    use super::{decode_entities, styled_text};

    #[test]
    fn formatting_tags_set_run_flags() {
        let runs = styled_text(
            "<b>bold</b> <i>italic</i> <u>under</u> <s>struck</s> plain",
        );
        let flag = |text: &str, pick: fn(&super::TextRun) -> bool| {
            runs.iter().find(|run| run.text == text).is_some_and(pick)
        };
        assert!(flag("bold", |run| run.bold));
        assert!(flag("italic", |run| run.italic));
        assert!(flag("under", |run| run.underline));
        assert!(flag("struck", |run| run.strikethrough));
        assert!(flag(" plain", |run| {
            !run.bold && !run.italic && !run.underline && !run.strikethrough
        }));
    }

    #[test]
    fn hidden_elements_and_buttons() {
        let runs = styled_text(
            "shown<div style=\"display: none\">secret</div><button>Toggle masks</button>",
        );
        let text: String = runs.iter().map(|run| run.text.as_str()).collect();
        assert_eq!(text, "shownToggle masks");
    }

    #[test]
    fn named_entities_decode() {
        assert_eq!(decode_entities("&eacute;t&eacute; &alpha;"), "été α");
    }
}
