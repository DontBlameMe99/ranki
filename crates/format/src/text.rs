use std::borrow::Cow;
use std::sync::LazyLock;

use percent_encoding::percent_decode_str;
use regex::Regex;

use crate::media::sha1_hex;

type Lookup<'a> = dyn Fn(&str) -> Option<String> + 'a;

static HTML_MEDIA_TAGS: LazyLock<Regex> = LazyLock::new(|| {
    #[expect(
        clippy::expect_used,
        reason = "the media tag pattern is a fixed literal"
    )]
    Regex::new(
        r#"(?xsi)
            <\b(?:img|audio|video|object|source|script|link|embed|iframe)\b
            (?:
                \s+[^\s>]+\s*=\s*"[^"]*"
              |
                \s+[^\s>]+\s*=\s*'[^']*'
              |
                \s+[^\s>]+\s*=\s*[^\s>]+
              |
                \s+[^\s>]+
            )*?
            \s+(src|data|href)\s*=\s*
            (?:
                "([^"]+?)"
              |
                '([^']+?)'
              |
                ([^\s>]+)
            )
        "#,
    )
    .expect("valid media tag pattern")
});

static CSS_URLS: LazyLock<Regex> = LazyLock::new(|| {
    #[expect(
        clippy::expect_used,
        reason = "the CSS url pattern is a fixed literal"
    )]
    Regex::new(r#"(?i)url\(\s*(?:"([^"]*)"|'([^']*)'|([^\s'")]+))\s*\)"#)
        .expect("valid CSS url pattern")
});

static SOUND_TAGS: LazyLock<Regex> = LazyLock::new(|| {
    #[expect(
        clippy::expect_used,
        reason = "the sound tag pattern is a fixed literal"
    )]
    Regex::new(r"(?is)\[sound:(.+?)\]").expect("valid sound tag pattern")
});

/// Quoted strings, sound tags and `src` or `data` values naming a file that
/// starts with an underscore, which Anki keeps out of reference tracking.
static UNDERSCORED_REFERENCES: LazyLock<Regex> = LazyLock::new(|| {
    #[expect(
        clippy::expect_used,
        reason = "the underscored reference pattern is a fixed literal"
    )]
    Regex::new(
        r#"(?x)
            \[sound:(_[^]]+)\]
          |
            "(_[^"]+)"
          |
            '(_[^']+)'
          |
            \b(?:src|data)=(_[^ >]+)
        "#,
    )
    .expect("valid underscored reference pattern")
});

static LATEX: LazyLock<Regex> = LazyLock::new(|| {
    #[expect(
        clippy::expect_used,
        reason = "the LaTeX marker pattern is a fixed literal"
    )]
    Regex::new(
        r"(?xsi)
            \[latex\](.+?)\[/latex\]
          |
            \[\$\](.+?)\[/\$\]
          |
            \[\$\$\](.+?)\[/\$\$\]
        ",
    )
    .expect("valid LaTeX marker pattern")
});

static LATEX_NEWLINES: LazyLock<Regex> = LazyLock::new(|| {
    #[expect(
        clippy::expect_used,
        reason = "the LaTeX newline pattern is a fixed literal"
    )]
    Regex::new(r"(?xi)<br( /)?>|<div>").expect("valid LaTeX newline pattern")
});

const HTML_TAG_MARKERS: [&str; 9] = [
    "<img", "<audio", "<video", "<object", "<source", "<script", "<link",
    "<embed", "<iframe",
];

fn has_html_media_tag(lower: &str) -> bool {
    HTML_TAG_MARKERS.iter().any(|marker| lower.contains(marker))
}

fn lowercase_markers(text: &str) -> Cow<'_, str> {
    if text.bytes().any(|byte| byte.is_ascii_uppercase()) {
        Cow::Owned(text.to_ascii_lowercase())
    } else {
        Cow::Borrowed(text)
    }
}

/// Removes HTML tags and decodes the entities Anki uses in note fields.
pub fn strip_html(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('<') {
        output.push_str(
            decode_entities(rest.get(..start).unwrap_or_default()).as_ref(),
        );
        let Some(after) = rest.get(start..).and_then(|tail| tail.find('>'))
        else {
            output.push_str(
                decode_entities(rest.get(start..).unwrap_or_default()).as_ref(),
            );
            return output;
        };
        let next = start
            .checked_add(1)
            .and_then(|value| value.checked_add(after))
            .unwrap_or(rest.len());
        rest = rest.get(next..).unwrap_or_default();
    }
    output.push_str(decode_entities(rest).as_ref());
    output
}

pub fn decode_entities(input: &str) -> Cow<'_, str> {
    if !input.contains('&') {
        return Cow::Borrowed(input);
    }
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('&') {
        output.push_str(rest.get(..start).unwrap_or_default());
        let tail = rest.get(start.saturating_add(1)..).unwrap_or_default();
        let Some(end) = tail.find(';') else {
            output.push('&');
            rest = tail;
            continue;
        };
        let entity = tail.get(..end).unwrap_or_default();
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" | "#160" => Some('\u{a0}'),
            _ => entity
                .strip_prefix('#')
                .and_then(|number| {
                    number.strip_prefix(['x', 'X']).map_or_else(
                        || number.parse::<u32>().ok(),
                        |hex| u32::from_str_radix(hex, 16).ok(),
                    )
                })
                .and_then(char::from_u32),
        };
        if let Some(character) = decoded {
            output.push(character);
        } else {
            output.push('&');
        }
        rest = tail.get(end.saturating_add(1)..).unwrap_or_default();
    }
    output.push_str(rest);
    Cow::Owned(output)
}

/// Encodes characters that would otherwise be read as HTML markup.
pub fn encode_entities(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    for character in input.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&#39;"),
            _ => output.push(character),
        }
    }
    output
}

/// Returns every media filename mentioned by a media tag or sound tag.
pub fn media_reference_names(text: &str, allow_css: bool) -> Vec<String> {
    let mut names = Vec::new();
    let lower = lowercase_markers(text);
    let mut push = |raw: &str| {
        let decoded = decode_entities(raw);
        names.push(decoded.as_ref().to_owned());
        let unescaped = percent_decode(decoded.as_ref());
        if unescaped != decoded.as_ref() {
            names.push(unescaped);
        }
    };
    if has_html_media_tag(&lower) {
        for name in HTML_MEDIA_TAGS.captures_iter(text).filter_map(|captures| {
            captures
                .get(2)
                .or_else(|| captures.get(3))
                .or_else(|| captures.get(4))
        }) {
            push(name.as_str());
        }
    }
    if allow_css && lower.contains("url(") {
        for name in CSS_URLS.captures_iter(text).filter_map(|captures| {
            captures
                .get(1)
                .or_else(|| captures.get(2))
                .or_else(|| captures.get(3))
        }) {
            push(name.as_str());
        }
    }
    if lower.contains("[sound:") {
        for name in SOUND_TAGS
            .captures_iter(text)
            .filter_map(|captures| captures.get(1))
        {
            push(name.as_str());
        }
    }
    if allow_css {
        for name in underscored_reference_names(text) {
            push(&name);
        }
    }
    names
}

fn underscored_reference_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    for captures in UNDERSCORED_REFERENCES.captures_iter(text) {
        names.extend(
            captures
                .iter()
                .skip(1)
                .flatten()
                .map(|name| name.as_str().to_owned()),
        );
    }
    names
}

/// Returns the LaTeX image filenames Anki renders for `[latex]` markers.
///
/// A note field does not record whether its note type renders LaTeX as SVG,
/// so both extensions are offered and only the files that exist are kept.
pub fn latex_media_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    for captures in LATEX.captures_iter(text) {
        let latex = match (captures.get(1), captures.get(2), captures.get(3)) {
            (Some(marker), _, _) => marker.as_str().to_owned(),
            (_, Some(marker), _) => format!("${}$", marker.as_str()),
            (_, _, Some(marker)) => format!(
                r"\begin{{displaymath}}{}\end{{displaymath}}",
                marker.as_str()
            ),
            _ => continue,
        };
        let source = strip_html(&LATEX_NEWLINES.replace_all(&latex, "\n"));
        // Anki's strip folds a non-breaking space into an ordinary one before
        // it hashes the rendered source.
        let folded = source.replace('\u{a0}', " ");
        let hash = sha1_hex(folded.as_bytes());
        names.push(format!("latex-{hash}.png"));
        names.push(format!("latex-{hash}.svg"));
    }
    names
}

/// Rewrites only filenames inside media tags, leaving ordinary text alone.
#[expect(
    clippy::excessive_nesting,
    reason = "each match type follows the same fixed rewrite pattern"
)]
pub fn rewrite_media_references<'a>(
    text: &'a str,
    lookup: &Lookup<'_>,
    allow_css: bool,
) -> Cow<'a, str> {
    let lower = lowercase_markers(text);
    if !(has_html_media_tag(&lower)
        || allow_css && lower.contains("url(")
        || lower.contains("[sound:"))
    {
        return Cow::Borrowed(text);
    }
    let html = if has_html_media_tag(&lower) {
        HTML_MEDIA_TAGS.replace_all(text, |captures: &regex::Captures| {
            let whole = captures.get(0).map_or("", |value| value.as_str());
            for group in 2..=4 {
                let Some(name) = captures.get(group) else {
                    continue;
                };
                let old = name.as_str();
                if let Some(replacement) = reference_replacement(old, lookup) {
                    return whole.replace(old, &replacement);
                }
            }
            whole.to_owned()
        })
    } else {
        Cow::Borrowed(text)
    };
    let html_lower = lowercase_markers(&html);
    let css = if allow_css && html_lower.contains("url(") {
        CSS_URLS.replace_all(&html, |captures: &regex::Captures| {
            replace_capture(captures, lookup)
        })
    } else {
        html
    };
    let css_lower = lowercase_markers(&css);
    let sound = if css_lower.contains("[sound:") {
        SOUND_TAGS.replace_all(&css, |captures: &regex::Captures| {
            replace_capture(captures, lookup)
        })
    } else {
        css
    };
    if sound == text {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(sound.into_owned())
    }
}

fn replace_capture(captures: &regex::Captures, lookup: &Lookup) -> String {
    let whole = captures.get(0).map_or("", |value| value.as_str());
    for group in [1, 2, 3] {
        let Some(name) = captures.get(group) else {
            continue;
        };
        if let Some(value) = reference_replacement(name.as_str(), lookup) {
            return whole.replace(name.as_str(), &value);
        }
    }
    whole.to_owned()
}

fn reference_replacement(old: &str, lookup: &Lookup) -> Option<String> {
    let decoded = decode_entities(old);
    let decoded_text = decoded.as_ref();
    let mut found = lookup(decoded_text);
    if decoded_text != old {
        found = found.or_else(|| lookup(old));
    }
    if found.is_none() && decoded_text.contains('%') {
        let unescaped = percent_decode(decoded_text);
        if unescaped != decoded_text {
            found = lookup(&unescaped);
        }
    }
    let replacement = found?;
    if replacement == decoded_text {
        return None;
    }
    if decoded_text == old {
        Some(replacement)
    } else {
        Some(encode_entities(&replacement))
    }
}

fn percent_decode(value: &str) -> String {
    percent_decode_str(value).decode_utf8_lossy().into_owned()
}

#[cfg(test)]
mod tests {

    // Reference handling generalized from fb2b63a3 (keep a reference as the
    // note wrote it), 84ce22c6 (keep filename case), and f4a9d671 (LaTeX
    // media names), plus the entity round trip the sort-field work in
    // 4e7906df stands on.
}
