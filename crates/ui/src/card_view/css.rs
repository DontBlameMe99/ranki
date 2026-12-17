use rune::{Align, Color};

use crate::theme::parse_hex_color;

#[derive(Clone, Debug, PartialEq)]
pub struct CardCss {
    pub font_size: Option<f32>,
    pub align: Align,
    pub color: Option<Color>,
    pub card_night_color: Option<Color>,
    pub cloze_color: Option<Color>,
    pub cloze_night_color: Option<Color>,
}

impl Default for CardCss {
    fn default() -> Self {
        Self {
            font_size: None,
            align: Align::Center,
            color: None,
            card_night_color: None,
            cloze_color: None,
            cloze_night_color: None,
        }
    }
}

impl CardCss {
    #[must_use]
    pub fn parse(css: &str) -> Self {
        let mut parsed = Self {
            align: Align::Center,
            ..Self::default()
        };
        for (selector, declarations) in rules(css) {
            parsed.apply_rule(&selector, &declarations);
        }
        parsed
    }

    fn apply_selector(&mut self, selector: &str, declarations: &str) {
        let color = declaration(declarations, "color");
        match selector {
            ".card" => self.apply_card(declarations),
            ".nightmode .card" => {
                self.card_night_color = color.or(self.card_night_color);
            }
            ".cloze" => self.cloze_color = color.or(self.cloze_color),
            ".nightmode .cloze" | ".nightmode.cloze" => {
                self.cloze_night_color = color.or(self.cloze_night_color);
            }
            _ => {}
        }
    }
    fn apply_rule(&mut self, selector: &str, declarations: &str) {
        for part in selector.split(',') {
            self.apply_selector(&normalize_selector(part), declarations);
        }
    }

    fn apply_card(&mut self, declarations: &str) {
        for part in declarations.split(';') {
            self.apply_declaration(part);
        }
    }

    fn apply_declaration(&mut self, part: &str) {
        let Some((property, value)) = part.split_once(':') else {
            return;
        };
        match property.trim().to_ascii_lowercase().as_str() {
            "font-size" => {
                self.font_size = font_size(value).or(self.font_size);
            }
            "text-align" => {
                self.align = text_align(value).unwrap_or(self.align);
            }
            "color" => self.color = css_color(value).or(self.color),
            _ => {}
        }
    }

    #[must_use]
    pub fn scaled_size(&self, stage: f32) -> f32 {
        self.font_size
            .map_or(stage, |size| (stage * size / 20.0).clamp(10.0, 120.0))
    }

    #[must_use]
    pub fn cloze_color(&self, night: bool) -> Option<Color> {
        if night {
            self.cloze_night_color.or(self.cloze_color)
        } else {
            self.cloze_color
        }
    }

    #[must_use]
    pub const fn card_color(&self, night: bool) -> Option<Color> {
        if night {
            self.card_night_color
        } else {
            self.color
        }
    }
}

fn text_align(value: &str) -> Option<Align> {
    let trimmed = value.trim();
    let cleaned = trimmed
        .strip_suffix("!important")
        .map_or(trimmed, str::trim_end);
    match cleaned.trim().to_ascii_lowercase().as_str() {
        "left" => Some(Align::Start),
        "right" => Some(Align::End),
        "center" => Some(Align::Center),
        _ => None,
    }
}

fn rules(css: &str) -> Vec<(String, String)> {
    let cleaned = strip_comments(css);
    let mut output = Vec::new();
    let mut rest = cleaned.as_str();
    while let Some((before, after)) = rest.split_once('}') {
        if let Some((selector, declarations)) = before.split_once('{') {
            output.push((selector.to_owned(), declarations.to_owned()));
        }
        rest = after;
    }
    output
}

fn strip_comments(css: &str) -> String {
    let mut output = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        output.push_str(rest.get(..start).unwrap_or(""));
        let tail = rest.get(start.saturating_add(2)..).unwrap_or("");
        match tail.find("*/") {
            Some(end) => rest = tail.get(end.saturating_add(2)..).unwrap_or(""),
            None => return output,
        }
    }
    output.push_str(rest);
    output
}

fn normalize_selector(selector: &str) -> String {
    selector
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn declaration(declarations: &str, name: &str) -> Option<Color> {
    declarations
        .split(';')
        .filter_map(|part| {
            let (property, value) = part.split_once(':')?;
            (property.trim().eq_ignore_ascii_case(name))
                .then(|| css_color(value))
                .flatten()
        })
        .next_back()
}

fn font_size(value: &str) -> Option<f32> {
    let trimmed = value.trim().trim_end_matches("!important").trim();
    let digits = trimmed.strip_suffix("px").unwrap_or(trimmed).trim();
    digits.parse::<f32>().ok().filter(|size| *size > 0.0)
}

fn css_color(value: &str) -> Option<Color> {
    let lowered = value
        .trim()
        .trim_end_matches("!important")
        .trim()
        .to_ascii_lowercase();
    if let Some(hex) = parse_hex_color(&lowered) {
        return Some(hex);
    }
    let named = match lowered.as_str() {
        "black" => "000000",
        "white" => "ffffff",
        "red" => "ff0000",
        "green" => "008000",
        "blue" => "0000ff",
        "lightblue" => "add8e6",
        "yellow" => "ffff00",
        "orange" => "ffa500",
        "purple" => "800080",
        "pink" => "ffc0cb",
        "gray" | "grey" => "808080",
        "cyan" => "00ffff",
        "magenta" => "ff00ff",
        "brown" => "a52a2a",
        _ => return None,
    };
    parse_hex_color(named)
}

#[cfg(test)]
mod tests {
    use super::CardCss;
    use crate::theme::parse_hex_color;
    use rune::Align;

    #[test]
    fn card_and_cloze_rules_parse() {
        let css = CardCss::parse(
            ".card { font-size: 26px; text-align: left; color: #ffcc00; }\n.cloze { color: blue; }\n.nightMode .cloze { color: lightblue; }\n.other { color: red; }",
        );
        assert_eq!(css.font_size, Some(26.0));
        assert_eq!(css.align, Align::Start);
        assert_eq!(css.color, parse_hex_color("#ffcc00"));
        assert_eq!(css.cloze_color(false), parse_hex_color("#0000ff"));
        assert_eq!(css.cloze_color(true), parse_hex_color("#add8e6"));
    }
}
