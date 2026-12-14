use std::collections::BTreeMap;

use crate::cloze::cloze_markers;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShapeKind {
    #[default]
    Rect,
    Ellipse,
    Polygon,
    Text,
}

impl ShapeKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rect => "rect",
            Self::Ellipse => "ellipse",
            Self::Polygon => "polygon",
            Self::Text => "text",
        }
    }

    #[must_use]
    // Anki writes a label as `c0`, so it never makes a card.
    pub const fn is_label(self) -> bool {
        matches!(self, Self::Text)
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "rect" => Some(Self::Rect),
            "ellipse" => Some(Self::Ellipse),
            "polygon" => Some(Self::Polygon),
            "text" => Some(Self::Text),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShapeMask {
    pub shape: ShapeKind,
    pub properties: BTreeMap<String, String>,
    pub ordinals: Vec<u32>,
    /// Exact marker body, preserved for Anki round trips.
    pub raw: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageOcclusionField {
    pub shapes: Vec<ShapeMask>,
    pub raw: String,
}

#[must_use]
pub fn parse_image_occlusion_field(text: &str) -> ImageOcclusionField {
    let mut shapes = Vec::new();
    for marker in cloze_markers(text) {
        let Some(mask) = parse_shape(marker.body, &marker.numbers) else {
            continue;
        };
        shapes.push(mask);
    }
    ImageOcclusionField {
        shapes,
        raw: text.to_owned(),
    }
}

fn parse_shape(body: &str, ordinals: &[u32]) -> Option<ShapeMask> {
    let mut parts = split_unescaped(body, ':').into_iter();
    if parts.next()? != "image-occlusion" {
        return None;
    }
    let shape = ShapeKind::parse(parts.next()?)?;
    let mut properties = BTreeMap::new();
    for part in parts {
        let mut pair = split_unescaped(part, '=').into_iter();
        let key = unescape(pair.next()?);
        // Anki keeps everything after the first = in the value.
        let value = unescape(&pair.collect::<Vec<_>>().join("="));
        let _ = properties.insert(key, value);
    }
    Some(ShapeMask {
        shape,
        properties,
        ordinals: ordinals.to_vec(),
        raw: body.to_owned(),
    })
}

fn split_unescaped(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut escaped = false;
    for (index, character) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == separator {
            parts.push(text.get(start..index).unwrap_or(""));
            start = index.saturating_add(character.len_utf8());
        }
    }
    parts.push(text.get(start..).unwrap_or(""));
    parts
}

#[expect(
    clippy::excessive_nesting,
    reason = "escaping is clearer in a single character pass"
)]
fn unescape(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character == '\\' {
            if let Some(next) = characters.next() {
                output.push(next);
            }
        } else {
            output.push(character);
        }
    }
    output
}
