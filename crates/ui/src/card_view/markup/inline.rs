use rune::Color;

use crate::card_view::content::{TextEffects, TextRun};
use crate::theme::parse_hex_color;

const HIDDEN_TAGS: [(&str, &str); 2] =
    [("<script", "</script>"), ("<style", "</style>")];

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

fn openable(href: &str) -> Option<String> {
    let decoded = decode_entities(href.trim());
    let lower = decoded.to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
        .then_some(decoded)
}

fn hidden_closing_at_start(rest: &str) -> Option<&'static str> {
    HIDDEN_TAGS.iter().find_map(|(opening, closing)| {
        rest.starts_with(opening).then_some(*closing)
    })
}

#[must_use]
pub fn styled_text(input: &str) -> Vec<TextRun> {
    StyledParser::new(input).run()
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Style {
    foreground: Option<Color>,
    background: Option<Color>,
    link: Option<String>,
    effects: TextEffects,
}

struct StyledParser<'a> {
    input: &'a str,
    runs: Vec<TextRun>,
    style: Style,
    stack: Vec<Style>,
    hidden: Option<(String, usize)>,
    cursor: usize,
}

impl<'a> StyledParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input,
            runs: Vec::new(),
            style: Style::default(),
            stack: Vec::new(),
            hidden: None,
            cursor: 0,
        }
    }

    fn run(mut self) -> Vec<TextRun> {
        while self.step() {}
        for run in &mut self.runs {
            run.text = decode_entities(&run.text);
        }
        self.runs
    }

    fn step(&mut self) -> bool {
        let Some(rest) = self.input.get(self.cursor..) else {
            return false;
        };
        if rest.is_empty() {
            return false;
        }
        if let Some(consumed) = self.skip_hidden_block(rest) {
            return consumed;
        }
        if self.hidden.is_some() {
            return self.step_hidden(rest);
        }
        if self.take_sound(rest) {
            return true;
        }
        if self.take_code_tag(rest) {
            return true;
        }
        if self.take_backtick(rest) {
            return true;
        }
        if self.take_markup(rest) {
            return true;
        }
        let Some(character) = rest.chars().next() else {
            return false;
        };
        let mut encoded = [0u8; 4];
        self.push_text(character.encode_utf8(&mut encoded));
        self.cursor = self.cursor.saturating_add(character.len_utf8());
        true
    }

    fn skip_hidden_block(&mut self, rest: &str) -> Option<bool> {
        let closing = hidden_closing_at_start(rest)?;
        let Some(end) = rest.find(closing) else {
            return Some(false);
        };
        self.cursor = self
            .cursor
            .saturating_add(end)
            .saturating_add(closing.len());
        Some(true)
    }

    fn step_hidden(&mut self, rest: &str) -> bool {
        if !rest.starts_with('<') {
            return self.skip_hidden_character(rest);
        }
        let Some(end) = rest.find('>') else {
            return self.skip_hidden_character(rest);
        };
        let tag_end = end.saturating_add(1);
        let tag = rest.get(..tag_end).unwrap_or("");
        let lower_tag = tag.to_ascii_lowercase();
        update_hidden(&mut self.hidden, tag, &lower_tag);
        self.cursor = self.cursor.saturating_add(tag_end);
        true
    }

    fn skip_hidden_character(&mut self, rest: &str) -> bool {
        let character = rest.chars().next().unwrap_or_default();
        self.cursor = self.cursor.saturating_add(character.len_utf8().max(1));
        true
    }

    fn take_sound(&mut self, rest: &str) -> bool {
        if !rest.starts_with("[sound:") {
            return false;
        }
        let Some(end) = rest.find(']') else {
            return false;
        };
        self.cursor = self.cursor.saturating_add(end).saturating_add(1);
        true
    }

    fn take_code_tag(&mut self, rest: &str) -> bool {
        if !rest.starts_with("<code") {
            return false;
        }
        let Some(tag_end) = rest.find('>') else {
            return false;
        };
        let body_start = tag_end.saturating_add(1);
        let Some(end) =
            rest.get(body_start..).and_then(|tail| tail.find("</code>"))
        else {
            return false;
        };
        let body = rest
            .get(body_start..body_start.saturating_add(end))
            .unwrap_or("");
        self.push_code(body);
        self.cursor = self
            .cursor
            .saturating_add(body_start)
            .saturating_add(end)
            .saturating_add("</code>".len());
        true
    }

    fn take_backtick(&mut self, rest: &str) -> bool {
        if !rest.starts_with('`') {
            return false;
        }
        let Some(end) = rest.get(1..).and_then(|tail| tail.find('`')) else {
            return false;
        };
        self.push_code(rest.get(1..end.saturating_add(1)).unwrap_or(""));
        self.cursor = self.cursor.saturating_add(end).saturating_add(2);
        true
    }

    fn take_markup(&mut self, rest: &str) -> bool {
        if !tag_start(rest) {
            return false;
        }
        let Some(end) = rest.find('>') else {
            return false;
        };
        let tag_end = end.saturating_add(1);
        let tag = rest.get(..tag_end).unwrap_or("");
        let lower_tag = tag.to_ascii_lowercase();
        let (element, closing) = tag_name(&lower_tag);
        if !closing
            && !is_void_element(element)
            && !tag.ends_with("/>")
            && hides_element(tag, &lower_tag)
        {
            self.hidden = Some((element.to_owned(), 1));
            self.cursor = self.cursor.saturating_add(tag_end);
            return true;
        }
        if line_break_tag(tag) {
            self.push_text("\n");
        }
        self.apply_tag(tag, &lower_tag);
        self.cursor = self.cursor.saturating_add(tag_end);
        true
    }

    fn apply_tag(&mut self, tag: &str, lower_tag: &str) {
        let (element, closing) = tag_name(lower_tag);
        let anchor = anchor_tag(lower_tag);
        let formatting = formatting_tag(element);
        let closes = lower_tag.starts_with("</span")
            || lower_tag.starts_with("</font")
            || anchor == Some(true)
            || (closing && formatting);
        if closes {
            self.style = self.stack.pop().unwrap_or_else(|| self.style.clone());
            return;
        }
        let opens = lower_tag.starts_with("<span")
            || lower_tag.starts_with("<font")
            || anchor == Some(false)
            || formatting;
        if !opens {
            return;
        }
        self.stack.push(self.style.clone());
        self.style = style_from_tag(tag, lower_tag, &self.style);
        apply_element_style(&mut self.style, element);
        if anchor == Some(false) {
            self.style.link =
                attribute(tag, lower_tag, "href").and_then(openable);
        }
    }

    fn push_text(&mut self, text: &str) {
        self.push_styled(text, false);
    }

    fn push_code(&mut self, text: &str) {
        self.push_styled(text, true);
    }

    fn push_styled(&mut self, text: &str, code: bool) {
        if text.is_empty() {
            return;
        }
        let mut effects = self.style.effects;
        effects.code |= code;
        let merges = self.runs.last().is_some_and(|last| {
            last.foreground == self.style.foreground
                && last.background == self.style.background
                && last.link == self.style.link
                && last.effects == effects
        });
        if merges && let Some(last) = self.runs.last_mut() {
            last.text.push_str(text);
            return;
        }
        self.runs.push(TextRun {
            text: text.to_owned(),
            foreground: self.style.foreground,
            background: self.style.background,
            effects,
            link: self.style.link.clone(),
            ..Default::default()
        });
    }
}

fn tag_start(rest: &str) -> bool {
    rest.starts_with('<')
        && rest
            .get(1..)
            .and_then(|tail| tail.chars().next())
            .is_some_and(|character| {
                character.is_ascii_alphabetic()
                    || matches!(character, '/' | '!' | '?')
            })
}

fn line_break_tag(tag: &str) -> bool {
    tag.starts_with("<br")
        || tag.starts_with("<hr")
        || tag.starts_with("</div")
        || tag.starts_with("</p")
}

fn formatting_tag(element: &str) -> bool {
    matches!(
        element,
        "b" | "strong" | "i" | "em" | "u" | "s" | "del" | "strike"
    )
}

fn apply_element_style(style: &mut Style, element: &str) {
    match element {
        "b" | "strong" => style.effects.bold = true,
        "i" | "em" => style.effects.italic = true,
        "u" => style.effects.underline = true,
        "s" | "del" | "strike" => style.effects.strikethrough = true,
        _ => {}
    }
}

fn update_hidden(
    hidden: &mut Option<(String, usize)>,
    tag: &str,
    lower_tag: &str,
) {
    let (element, closing) = tag_name(lower_tag);
    let Some((name, depth)) = hidden.as_mut() else {
        return;
    };
    if element != name.as_str() || tag.ends_with("/>") {
        return;
    }
    if !closing {
        *depth = depth.saturating_add(1);
        return;
    }
    *depth = depth.saturating_sub(1);
    if *depth == 0 {
        *hidden = None;
    }
}

fn style_from_tag(tag: &str, lower_tag: &str, parent: &Style) -> Style {
    let mut style = parent.clone();
    if let Some(declarations) = attribute(tag, lower_tag, "style") {
        for declaration in declarations.split(';') {
            apply_declaration(&mut style, declaration, parent);
        }
    }
    if let Some(classes) = attribute(tag, lower_tag, "class") {
        let cloze = classes
            .split_whitespace()
            .any(|class| class.eq_ignore_ascii_case("cloze"));
        if cloze {
            style.effects.cloze = true;
        }
    }
    if let Some(value) = attribute(tag, lower_tag, "color") {
        style.foreground = css_color(value, parent.foreground);
    }
    style
}

fn apply_declaration(style: &mut Style, declaration: &str, parent: &Style) {
    let Some((property, value)) = declaration.split_once(':') else {
        return;
    };
    match property.trim() {
        "color" => {
            style.foreground = css_color(value, parent.foreground);
        }
        "background-color" | "background" => {
            style.background = css_color(value, parent.background);
        }
        "font-weight" => {
            style.effects.bold = font_weight_bold(value);
        }
        "font-style" => {
            let trimmed = value.trim();
            style.effects.italic = trimmed.eq_ignore_ascii_case("italic")
                || trimmed.eq_ignore_ascii_case("oblique");
        }
        "text-decoration" | "text-decoration-line" => {
            let lowered = value.trim().to_ascii_lowercase();
            style.effects.underline = lowered.contains("underline");
            style.effects.strikethrough = lowered.contains("line-through");
        }
        _ => {}
    }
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
    let normalized = value.trim().to_ascii_lowercase();
    matches!(normalized.as_str(), "bold" | "bolder")
        || normalized.parse::<u32>().is_ok_and(|weight| weight >= 600)
}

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

pub(in crate::card_view) fn hides_element(tag: &str, lower: &str) -> bool {
    attribute(tag, lower, "style").is_some_and(|declarations| {
        declarations.split(';').any(is_display_none)
    })
}

fn is_display_none(declaration: &str) -> bool {
    let Some((property, value)) = declaration.split_once(':') else {
        return false;
    };
    let trimmed = value.trim();
    let cleaned = trimmed
        .strip_suffix("!important")
        .map_or(trimmed, str::trim_end);
    property.trim().eq_ignore_ascii_case("display")
        && cleaned.eq_ignore_ascii_case("none")
}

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
    let lowered = value.trim().to_ascii_lowercase();
    match lowered.as_str() {
        "inherit" | "initial" | "unset" => inherited,
        "transparent" => None,
        _ => parse_hex_color(&lowered),
    }
}

#[must_use]
pub fn strip_tags(input: &str) -> String {
    let text = styled_text(input)
        .iter()
        .map(|run| run.text.as_str())
        .collect::<String>();
    normalize_newlines(&text)
}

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
    use super::styled_text;

    #[test]
    fn formatting_tags_set_run_flags() {
        let runs = styled_text(
            "<b>bold</b> <i>italic</i> <u>under</u> <s>struck</s> plain",
        );
        let flag = |text: &str, pick: fn(&super::TextRun) -> bool| {
            runs.iter().find(|run| run.text == text).is_some_and(pick)
        };
        assert!(flag("bold", |run| run.effects.bold));
        assert!(flag("italic", |run| run.effects.italic));
        assert!(flag("under", |run| run.effects.underline));
        assert!(flag("struck", |run| run.effects.strikethrough));
        assert!(flag(" plain", |run| {
            !run.effects.bold
                && !run.effects.italic
                && !run.effects.underline
                && !run.effects.strikethrough
        }));
        let runs = styled_text(
            "shown<div style=\"display: none\">secret</div><button>Toggle masks</button>",
        );
        let text: String = runs.iter().map(|run| run.text.as_str()).collect();
        assert_eq!(text, "shownToggle masks");
    }
}
