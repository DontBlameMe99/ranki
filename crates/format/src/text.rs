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
    use proptest::collection::vec;
    use proptest::prelude::*;
    use proptest::sample::select;
    use proptest::string::string_regex;

    use super::decode_entities;
    use super::encode_entities;
    use super::latex_media_names;
    use super::media_reference_names;
    use super::percent_decode;
    use super::rewrite_media_references;
    use super::strip_html;
    use crate::media::percent_encode;
    use crate::media::sha1_hex;

    use std::borrow::Cow;

    #[test]
    fn strips_tags_and_decodes_entities() {
        assert_eq!(strip_html("<b>A&#233;</b> &amp; tea"), "Aé & tea");
    }

    #[test]
    fn finds_only_media_references() {
        let fields = "<img src='one.png'> [sound:two.mp3] plain one.png";
        assert_eq!(
            media_reference_names(fields, false),
            ["one.png", "two.mp3"]
        );
    }

    #[test]
    fn accepts_whitespace_around_media_attributes() {
        assert_eq!(
            media_reference_names("<img src = \"pic.png\" alt='x'>", false),
            ["pic.png"]
        );
    }

    #[test]
    fn ignores_similarly_named_attributes() {
        assert_eq!(
            media_reference_names(
                "<img data-src=placeholder.png src=real.png>",
                false,
            ),
            ["real.png"]
        );
    }

    #[test]
    fn trims_unquoted_css_url_whitespace() {
        assert_eq!(media_reference_names("url(logo.png )", true), ["logo.png"]);
        assert_eq!(
            media_reference_names("url(\"my file.png\")", true),
            ["my file.png"]
        );
    }

    #[test]
    fn sound_markers_are_case_insensitive() {
        assert_eq!(
            media_reference_names("[SOUND:clip.mp3]", false),
            ["clip.mp3"]
        );
    }

    #[test]
    fn css_urls_are_not_matched_in_note_text() {
        assert_eq!(
            media_reference_names("Use url(logo.png) in CSS", false),
            Vec::<String>::new()
        );
        assert_eq!(media_reference_names("url(logo.png)", true), ["logo.png"]);
    }

    #[test]
    fn rewrites_only_media_references() {
        let lookup =
            |name: &str| (name == "one.png").then(|| "new.png".to_owned());
        let text =
            "one.png <img src=one.png> <div>one.png</div> [sound:one.png]";
        assert_eq!(
            rewrite_media_references(text, &lookup, false),
            "one.png <img src=new.png> <div>one.png</div> [sound:new.png]"
        );
    }

    #[test]
    fn finds_uppercase_and_encoded_references() {
        let text =
            "<IMG SRC=\"old%20pic.png\"> [SOUND:clip.mp3] URL(\"a&amp;b.png\")";
        assert_eq!(
            media_reference_names(text, true),
            ["old%20pic.png", "old pic.png", "a&b.png", "clip.mp3"]
        );
    }

    #[test]
    fn rewrites_uppercase_markers() {
        let lookup = |name: &str| match name {
            "pic.png" => Some("new.png".to_owned()),
            "logo.png" => Some("brand.png".to_owned()),
            "clip.mp3" => Some("new.mp3".to_owned()),
            _ => None,
        };
        let text = "<IMG SRC=pic.png> [SOUND:clip.mp3] URL('logo.png')";
        assert_eq!(
            rewrite_media_references(text, &lookup, true),
            "<IMG SRC=new.png> [SOUND:new.mp3] URL('brand.png')"
        );
    }

    #[test]
    fn rewrites_encoded_and_entity_references() {
        let lookup = |name: &str| match name {
            "old file.png" => Some("new sound.mp3".to_owned()),
            "a&amp;b.png" => Some("x&y.png".to_owned()),
            _ => None,
        };
        let text = "<img src=\"old%20file.png\"> <img src=\"a&amp;b.png\">";
        assert_eq!(
            rewrite_media_references(text, &lookup, false),
            "<img src=\"new sound.mp3\"> <img src=\"x&amp;y.png\">"
        );
    }

    #[test]
    fn keeps_a_reference_that_already_names_its_file() {
        let lookup = |name: &str| match name {
            "Yo soy bajo..mp3" => Some("Yo soy bajo..mp3".to_owned()),
            "Él tiene un monopatín..mp3" => {
                Some("Él tiene un monopatín..mp3".to_owned())
            }
            _ => None,
        };
        let text =
            "<img src=\"Yo soy bajo..mp3\"> [sound:Él tiene un monopatín..mp3]";
        let rewritten = rewrite_media_references(text, &lookup, false);
        assert!(matches!(&rewritten, Cow::Borrowed(_)));
        assert_eq!(rewritten, text);
    }

    #[test]
    fn writes_a_renamed_file_literally() {
        let lookup = |name: &str| match name {
            "old photo.png" => Some("new photo.png".to_owned()),
            _ => None,
        };
        let text = "<img src=\"old photo.png\"> [sound:old photo.png]";
        assert_eq!(
            rewrite_media_references(text, &lookup, false),
            "<img src=\"new photo.png\"> [sound:new photo.png]"
        );
    }

    #[test]
    fn leaves_a_reference_to_a_missing_file_alone() {
        let lookup = |name: &str| {
            (name == "present.png").then(|| "renamed.png".to_owned())
        };
        let text = "<img src=\"missing file.png\"> [sound:gone.mp3]";
        let rewritten = rewrite_media_references(text, &lookup, false);
        assert!(matches!(&rewritten, Cow::Borrowed(_)));
        assert_eq!(rewritten, text);
    }

    #[test]
    fn percent_encoding_round_trips_media_names() {
        let cases = [
            ("plain.png", "plain.png"),
            ("my photo.png", "my%20photo.png"),
            ("1+1=2.png", "1%2B1%3D2.png"),
            ("100%.png", "100%25.png"),
            ("naïve.png", "na%C3%AFve.png"),
            ("日本語.png", "%E6%97%A5%E6%9C%AC%E8%AA%9E.png"),
            ("My%20Photo.png", "My%2520Photo.png"),
            (
                "tilde~dash-name_under.dot.png",
                "tilde~dash-name_under.dot.png",
            ),
        ];
        for (name, anki) in cases {
            assert_eq!(percent_encode(name), anki, "{name}");
            assert_eq!(percent_decode(anki), name, "{anki}");
            assert_eq!(percent_encode(&percent_decode(anki)), anki, "{anki}");
        }
    }

    #[test]
    fn skips_regex_work_without_markers() {
        let text = "plain <div>image</div> sound: clip.png url logo.png";
        assert_eq!(media_reference_names(text, true), Vec::<String>::new());
        let rewritten = rewrite_media_references(
            text,
            &|_| Some("changed".to_owned()),
            true,
        );
        assert!(matches!(&rewritten, Cow::Borrowed(_)));
        assert_eq!(rewritten, text);
    }

    #[test]
    fn latex_markers_name_the_rendered_image() {
        let hash = sha1_hex(b"x^2");
        assert_eq!(
            latex_media_names("[latex]x^2[/latex]"),
            [format!("latex-{hash}.png"), format!("latex-{hash}.svg")]
        );
        assert_eq!(latex_media_names("plain field"), Vec::<String>::new());
    }

    #[test]
    fn hexadecimal_entities_decode_like_anki() {
        let folded = sha1_hex(b"a b");
        assert_eq!(
            latex_media_names("[latex]a&#x20;b[/latex]"),
            [format!("latex-{folded}.png"), format!("latex-{folded}.svg")]
        );
        assert_eq!(
            latex_media_names("[latex]a&#32;b[/latex]"),
            [format!("latex-{folded}.png"), format!("latex-{folded}.svg")]
        );
    }

    #[test]
    fn latex_entities_fold_the_way_strip_html_folds_them() {
        let folded = sha1_hex(b"a b");
        assert_eq!(
            latex_media_names("[latex]a&nbsp;b[/latex]"),
            [format!("latex-{folded}.png"), format!("latex-{folded}.svg")]
        );
    }

    #[test]
    fn latex_markers_hash_the_text_anki_renders() {
        let inline = sha1_hex(b"$x$");
        let display = sha1_hex(br"\begin{displaymath}y\end{displaymath}");
        let broken_line = sha1_hex(b"a\nb");
        assert_eq!(
            latex_media_names("[$]x[/$]"),
            [format!("latex-{inline}.png"), format!("latex-{inline}.svg")]
        );
        assert_eq!(
            latex_media_names("[$$]y[/$$]"),
            [
                format!("latex-{display}.png"),
                format!("latex-{display}.svg")
            ]
        );
        assert_eq!(
            latex_media_names("[latex]a<br>b[/latex]"),
            [
                format!("latex-{broken_line}.png"),
                format!("latex-{broken_line}.svg")
            ]
        );
    }

    #[test]
    fn underscored_references_are_scanned_only_with_css() {
        let template = r#"<div title="_kanji.js"></div>"#;
        assert_eq!(media_reference_names(template, true), ["_kanji.js"]);
        assert_eq!(
            media_reference_names(template, false),
            Vec::<String>::new()
        );
        assert_eq!(
            media_reference_names(r#"@import "_theme.css";"#, true),
            ["_theme.css"]
        );
    }

    // Reference handling generalized from fb2b63a3 (keep a reference as the
    // note wrote it), 84ce22c6 (keep filename case), and f4a9d671 (LaTeX
    // media names), plus the entity round trip the sort-field work in
    // 4e7906df stands on.

    fn media_name(words: (&str, &str)) -> String {
        format!("{} {}.PNG", words.0, words.1)
    }

    fn name_strategy() -> impl Strategy<Value = String> {
        (
            string_regex("[a-zA-Z0-9é]{1,8}").unwrap(),
            string_regex("[a-zA-Z0-9é]{1,8}").unwrap(),
        )
            .prop_map(|words| media_name((&words.0, &words.1)))
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn encoded_entities_decode_back_to_the_input(
            chars in vec(
                select(vec![
                    'a', '&', '<', '>', '"', '\'', '#', '3', '9', ';', 'é', ' ',
                ]),
                0..40,
            )
        ) {
            let text: String = chars.iter().collect();
            let encoded = encode_entities(&text);
            let decoded = decode_entities(&encoded);
            prop_assert_eq!(decoded.as_ref(), text.as_str());
        }

        #[test]
        fn references_are_found_exactly_as_written(
            name in name_strategy(),
            sound in name_strategy(),
        ) {
            prop_assume!(name != sound);
            let text = format!(
                "<img src=\"{name}\"> [sound:{sound}] url(\"{name}\") {name}"
            );
            let found = media_reference_names(&text, true);
            prop_assert!(
                found.iter().filter(|n| *n == &name).count() >= 2,
                "{name} in {found:?}"
            );
            prop_assert!(found.contains(&sound), "{sound} in {found:?}");
            let plain = media_reference_names(&name, true);
            prop_assert!(plain.iter().all(|n| n != &name), "{found:?}");
        }

        #[test]
        fn an_identity_lookup_leaves_every_reference_alone(
            name in name_strategy(),
            sound in name_strategy(),
        ) {
            let lookup = |found: &str| Some(found.to_owned());
            let text = format!("<img src=\"{name}\"> [sound:{sound}] {name}");
            let rewritten = rewrite_media_references(&text, &lookup, true);
            prop_assert_eq!(rewritten.as_ref(), text.as_str());
        }

        #[test]
        fn a_renamed_file_is_written_literally_never_percent_encoded(
            plain in string_regex("[a-z]{1,6}").unwrap(),
            stored in name_strategy(),
        ) {
            let shown = format!("{plain}%20pic.png");
            let decoded = format!("{plain} pic.png");
            let lookup = |found: &str| {
                (found == decoded).then(|| stored.clone())
            };
            let text = format!("<img src=\"{shown}\">");
            let rewritten = rewrite_media_references(&text, &lookup, false);
            prop_assert!(
                rewritten.contains(&stored),
                "{stored} not in {rewritten:?} (from {text:?})"
            );
            prop_assert!(!rewritten.contains("%20"), "{rewritten:?}");
        }

        #[test]
        fn latex_names_are_a_png_svg_pair_for_the_rendered_source(
            left in string_regex("[a-z0-9+ ]{1,20}").unwrap(),
            right in string_regex("[a-z0-9+ ]{1,20}").unwrap(),
        ) {
            let text = format!("[latex]{left}[/latex]");
            let names = latex_media_names(&text);
            prop_assert_eq!(names.len(), 2);
            let png = &names[0];
            let svg = &names[1];
            prop_assert!(png.starts_with("latex-") && png.rsplit('.').next().is_some_and(|ext| ext.eq_ignore_ascii_case("png")), "{png}");
            prop_assert!(svg.starts_with("latex-") && svg.rsplit('.').next().is_some_and(|ext| ext.eq_ignore_ascii_case("svg")), "{svg}");
            prop_assert_eq!(&png[6..46], &svg[6..46]);
            prop_assert!(
                png[6..46].bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                "{png}"
            );
            prop_assert_eq!(latex_media_names(&text), names.clone());
            if left != right {
                let other = latex_media_names(&format!("[latex]{right}[/latex]"));
                prop_assert_ne!(other, names.clone());
                let folded = format!("[latex]{}[/latex]", left.replace(' ', "\u{a0}"));
                prop_assert_eq!(latex_media_names(&folded), names);
            }
        }
    }
}
