//! HTML stripping, media references and entity decoding.

use std::convert::Infallible;

use html5gum::Span;
use html5gum::Tokenizer;
use html5gum::emitters::callback::{CallbackEmitter, CallbackEvent};

use super::fields::normalize_field;
use crate::entities;

/// Converts one field to the text Anki uses for display, sorting, and checking.
///
/// Media references remain as filenames so `<img src="x.png">` and
/// `[sound:x.mp3]` both become `x.png` and `x.mp3` respectively.
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "Anki's text helper exposes both independent flags"
)]
pub fn html_to_text_line(
    html: &str,
    preserve_media_filenames: bool,
    normalize_text: bool,
) -> String {
    let mut field = html.to_owned();
    normalize_field(&mut field, normalize_text);
    let spaced = replace_persistent_spacers(&field);
    let plain = remove_type_tags(&spaced);
    let with_sound = replace_sound_tags(&plain, preserve_media_filenames);
    let stripped = if preserve_media_filenames {
        strip_html_preserving_media_filenames(&with_sound)
    } else {
        strip_html(&with_sound)
    };
    stripped.trim().to_owned()
}

#[must_use]
pub fn strip_html(input: &str) -> String {
    decode_entities(&remove_tags(input)).replace('\u{a0}', " ")
}

#[must_use]
pub fn strip_html_preserving_media_filenames(html: &str) -> String {
    strip_html_preserving_media_filenames_with(html, false)
}

#[must_use]
pub fn strip_html_preserving_media_filenames_with(
    html: &str,
    normalize_text: bool,
) -> String {
    let mut field = html.to_owned();
    normalize_field(&mut field, normalize_text);
    let with_media = replace_media_tags(&field);
    let stripped = remove_tags(&with_media);
    decode_entities(&stripped).replace('\u{a0}', " ")
}

fn replace_persistent_spacers(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(character) = rest.chars().next() {
        if character == '\n' {
            output.push(' ');
            rest = rest.get(1..).unwrap_or("");
            continue;
        }
        if character == '<' {
            if let Some(length) = br_spacer_len(rest) {
                output.push(' ');
                rest = rest.get(length..).unwrap_or("");
                continue;
            }
            if starts_with_ci(rest, "<div>") {
                output.push(' ');
                rest = rest.get(5..).unwrap_or("");
                continue;
            }
        }
        output.push(character);
        rest = rest.get(character.len_utf8()..).unwrap_or("");
    }
    output
}

fn br_spacer_len(rest: &str) -> Option<usize> {
    if !starts_with_ci(rest, "<br") {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut index = 3usize;
    while bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
        index = index.saturating_add(1);
    }
    if bytes.get(index) == Some(&b'/') {
        index = index.saturating_add(1);
        while bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
            index = index.saturating_add(1);
        }
    }
    if bytes.get(index) == Some(&b'>') {
        Some(index.saturating_add(1))
    } else {
        None
    }
}

fn starts_with_ci(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn remove_type_tags(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("[[type:") {
        let (prefix, tail) = rest.split_at(start);
        output.push_str(prefix);
        if let Some(end) = tail.find("]]") {
            let (_, after) = tail.split_at(end.saturating_add(2));
            rest = after;
        } else {
            output.push_str(tail);
            return output;
        }
    }
    output.push_str(rest);
    output
}

fn replace_sound_tags(input: &str, preserve_filename: bool) -> String {
    let needle = "[sound:";
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find(needle) {
        let (prefix, tail) = rest.split_at(start);
        output.push_str(prefix);
        let after_open = tail.get(needle.len()..).unwrap_or("");
        if let Some(end) = after_open.find(']') {
            let (filename, after) = after_open.split_at(end);
            if preserve_filename {
                output.push_str(filename);
            }
            rest = after.get(1..).unwrap_or("");
        } else {
            output.push_str(tail);
            return output;
        }
    }
    output.push_str(rest);
    output
}

const MEDIA_TAGS: [&[u8]; 5] =
    [b"img", b"audio", b"video", b"object", b"source"];

/// Replaces media tags with their filename, keeping every other byte as is.
fn replace_media_tags(html: &str) -> String {
    let mut rewrite = MediaRewrite {
        html,
        output: String::with_capacity(html.len()),
        copied: 0,
        tag: None,
        accepting: false,
    };
    let tokenizer = Tokenizer::new_with_emitter(
        html,
        CallbackEmitter::new(|event: CallbackEvent<'_>, span: Span<usize>| {
            rewrite.handle(&event, span);
            None::<Infallible>
        }),
    );
    let _ = tokenizer.finish();
    rewrite.finish()
}

struct MediaRewrite<'a> {
    html: &'a str,
    output: String,
    copied: usize,
    tag: Option<MediaTag>,
    accepting: bool,
}

#[derive(Clone, Copy)]
struct MediaTag {
    start: usize,
    reference: bool,
    value: Option<Span<usize>>,
}

impl MediaRewrite<'_> {
    fn handle(&mut self, event: &CallbackEvent<'_>, span: Span<usize>) {
        match event {
            CallbackEvent::OpenStartTag { name } => {
                self.accepting = false;
                self.tag = MEDIA_TAGS.contains(name).then_some(MediaTag {
                    start: span.start,
                    reference: false,
                    value: None,
                });
            }
            CallbackEvent::AttributeName { name } => {
                self.accepting = false;
                if let Some(tag) = self.tag.as_mut()
                    && (name == b"src" || name == b"data")
                    && !tag.reference
                    && assigned(self.html, span.end)
                {
                    tag.reference = true;
                    self.accepting = true;
                }
            }
            CallbackEvent::AttributeValue { .. } => {
                if let Some(tag) = self.tag.as_mut()
                    && self.accepting
                    && tag.value.is_none()
                {
                    tag.value = Some(span);
                }
                self.accepting = false;
            }
            CallbackEvent::CloseStartTag { .. } => {
                if let Some(tag) = self.tag.take() {
                    self.push(tag, span.end);
                }
            }
            CallbackEvent::EndTag { .. }
            | CallbackEvent::String { .. }
            | CallbackEvent::Comment { .. }
            | CallbackEvent::Doctype { .. }
            | CallbackEvent::ProcessingInstruction { .. }
            | CallbackEvent::Error(_) => {}
        }
    }

    /// Writes the tag's filename, or the tag itself when it names no media.
    fn push(&mut self, tag: MediaTag, end: usize) {
        self.output
            .push_str(self.html.get(self.copied..tag.start).unwrap_or(""));
        self.copied = end;
        match filename(self.html, tag) {
            Some(name) => {
                self.output.push(' ');
                self.output.push_str(name);
                self.output.push(' ');
            }
            None => {
                self.output
                    .push_str(self.html.get(tag.start..end).unwrap_or(""));
            }
        }
    }

    fn finish(mut self) -> String {
        self.output
            .push_str(self.html.get(self.copied..).unwrap_or(""));
        self.output
    }
}

/// The filename a media tag names, or `None` for tags without `src` or `data`.
fn filename(html: &str, tag: MediaTag) -> Option<&str> {
    if !tag.reference {
        return None;
    }
    tag.value
        .map_or(Some(""), |value| html.get(value.start..value.end))
}

/// Whether an attribute name is followed by `=`, which the tokenizer only
/// reports indirectly, through a value event when the value is not empty.
fn assigned(html: &str, name_end: usize) -> bool {
    html.get(name_end..)
        .unwrap_or("")
        .trim_start()
        .starts_with('=')
}

pub(super) fn remove_tags(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('<') {
        let (prefix, tail) = rest.split_at(start);
        output.push_str(prefix);
        let lowered = tail.to_ascii_lowercase();
        let mut skipped = None;
        for (open, close) in [
            ("<!--", "-->"),
            ("<style", "</style>"),
            ("<script", "</script>"),
        ] {
            if lowered.starts_with(open) {
                if let Some(end) = lowered.find(close) {
                    skipped = Some(end.saturating_add(close.len()));
                }
                break;
            }
        }
        if let Some(length) = skipped {
            rest = tail.get(length..).unwrap_or("");
            continue;
        }
        if let Some(end) = tail.find('>') {
            let (_, after) = tail.split_at(end.saturating_add(1));
            rest = after;
        } else {
            output.push_str(tail);
            return output;
        }
    }
    output.push_str(rest);
    output
}

pub(super) fn decode_entities(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('&') {
        let (prefix, tail) = rest.split_at(start);
        output.push_str(prefix);
        let after = tail.get(1..).unwrap_or("");
        let Some(end) = after.find(';') else {
            output.push_str(tail);
            return output;
        };
        let entity = after.get(..end).unwrap_or("");
        if entity.is_empty()
            || entity.len() > 32
            || entity.chars().any(char::is_whitespace)
        {
            output.push('&');
            rest = after;
            continue;
        }
        if let Some(decoded) = decode_entity(entity) {
            if decoded == '\u{a0}' {
                output.push(' ');
            } else {
                output.push(decoded);
            }
            rest = after.get(end.saturating_add(1)..).unwrap_or("");
        } else {
            output.push('&');
            rest = after;
        }
    }
    output.push_str(rest);
    output
}

fn decode_entity(entity: &str) -> Option<char> {
    if let Some(digits) = entity.strip_prefix('#') {
        let (radix, numeric) = digits
            .strip_prefix('x')
            .or_else(|| digits.strip_prefix('X'))
            .map_or((10, digits), |hex| (16, hex));
        let code = u32::from_str_radix(numeric, radix).ok()?;
        return char::from_u32(code);
    }
    entities::named(entity).and_then(|value| value.chars().next())
}

#[cfg(test)]
mod tests {
    use super::html_to_text_line;

    #[test]
    fn html_to_text_matches_anki_vectors() {
        assert_eq!(html_to_text_line("plain", true, true), "plain");
        assert_eq!(
            html_to_text_line(
                "<b>hello</b><br>world<div>again</div>",
                true,
                true
            ),
            "hello world again"
        );
        assert_eq!(
            html_to_text_line(
                "<img src=photo.png> [sound:voice.mp3]",
                true,
                true
            ),
            "photo.png  voice.mp3"
        );
        assert_eq!(
            html_to_text_line(
                "<img src=photo.png> [sound:voice.mp3]",
                false,
                true
            ),
            ""
        );
        assert_eq!(
            html_to_text_line(
                "<audio src='a.mp3'><source data=b.ogg>",
                true,
                true
            ),
            "a.mp3  b.ogg"
        );
        assert_eq!(
            html_to_text_line(
                "<!--hidden--><style>x</style><script>y</script>kept",
                true,
                true
            ),
            "kept"
        );
        assert_eq!(
            html_to_text_line("before <b>after", true, true),
            "before after"
        );
        assert_eq!(
            html_to_text_line("before <b after", true, true),
            "before <b after"
        );
        assert_eq!(html_to_text_line("[[type:cloze]]word", true, true), "word");
    }

    #[test]
    fn entities_and_whitespace_match_anki() {
        assert_eq!(
            html_to_text_line("&amp; &lt; &gt; &quot; &apos;", true, true),
            "& < > \" '"
        );
        assert_eq!(
            html_to_text_line("&Alpha; &#65; &#x1F600;", true, true),
            "Α A 😀"
        );
        assert_eq!(html_to_text_line("a&nbsp;b&#160;c", true, true), "a b c");
        assert_eq!(html_to_text_line("a\u{a0}b", true, true), "a b");
        assert_eq!(html_to_text_line("&unknown;", true, true), "&unknown;");
        assert_eq!(html_to_text_line("A&nbsp;B [sound:x]", false, true), "A B");
    }
}

#[cfg(test)]
mod recorded {
    use super::html_to_text_line;
    use super::strip_html_preserving_media_filenames_with;

    /// Field text and display text for the same inputs, recorded from the
    /// hand-rolled scanner this tokenizer replaces. Sort fields, checksums and
    /// note text all come from these two functions, so each value is pinned
    /// byte for byte.
    const FIELD_TEXT: &[(&str, &str, &str)] = &[
        ("plain", "plain", "plain"),
        (
            "<img src=photo.png> [sound:voice.mp3]",
            " photo.png  [sound:voice.mp3]",
            "photo.png  voice.mp3",
        ),
        (
            "<audio src='a.mp3'><source data=b.ogg>",
            " a.mp3  b.ogg ",
            "a.mp3  b.ogg",
        ),
        ("<img src=photo.png>", " photo.png ", "photo.png"),
        ("before <b>after", "before after", "before after"),
        ("before <b after", "before <b after", "before <b after"),
        (
            "<!--hidden--><style>x</style><script>y</script>kept",
            "kept",
            "kept",
        ),
        ("<img src=shared.png>", " shared.png ", "shared.png"),
        (
            "<img src=\"photo.png\">front",
            " photo.png front",
            "photo.png front",
        ),
        ("<img src=my_pic.png>", " my_pic.png ", "my_pic.png"),
        (
            "<img src=french%20photo.png>",
            " french%20photo.png ",
            "french%20photo.png",
        ),
        (
            "<img src=\"m000001.png\"> front",
            " m000001.png  front",
            "m000001.png  front",
        ),
        ("<img src=\"diagram.png\">", " diagram.png ", "diagram.png"),
        (
            "<img src = \"template.png\">{{Front}}",
            " template.png {{Front}}",
            "template.png {{Front}}",
        ),
        (
            "<img src=https://example.com/logo.png> front",
            " https://example.com/logo.png  front",
            "https://example.com/logo.png  front",
        ),
        (
            "<img src=cafe\u{301}.png> front",
            " cafe\u{301}.png  front",
            "café.png  front",
        ),
        (
            "<img src=\"bad:name?.png\"> front",
            " bad:name?.png  front",
            "bad:name?.png  front",
        ),
        ("<img src=\"a&amp;b.png\">", " a&b.png ", "a&b.png"),
        (
            "<img src=\"per%20cent.png\">",
            " per%20cent.png ",
            "per%20cent.png",
        ),
        ("<IMG SRC=Up.PNG>x", " Up.PNG x", "Up.PNG x"),
        ("<img src>", "", ""),
        ("<img src=\"\">", "  ", ""),
        ("<img src=a.png />x", " a.png x", "a.png x"),
        ("<img src=a.png/>x", " a.png/ x", "a.png/ x"),
        ("<img data=d.png src=s.png>", " d.png ", "d.png"),
        ("<audio data=b.ogg src=a.mp3>", " b.ogg ", "b.ogg"),
        ("<img src=x alt>", " x ", "x"),
        ("<img alt src=x>", " x ", "x"),
        ("<img src alt=x>", "", ""),
        ("<img src=x src=y>", " x ", "x"),
        ("{{c1::<b>foo}}</b>", "{{c1::foo}}", "{{c1::foo}}"),
        ("<!--<img src=x>-->kept", "kept", "kept"),
        ("<style>a<img src=x>b</style>", "", ""),
        ("<script>var a = '<img src=x>';</script>t", "t", "t"),
        ("<title>a<img src=x></title>t", "a x t", "a x t"),
        ("<textarea><img src=x></textarea>t", " x t", "x t"),
        ("<img title=\"style=x\" src=t.png>", " t.png ", "t.png"),
        (
            "<img src=\"line\nbreak.png\">z",
            " line\nbreak.png z",
            "line break.png z",
        ),
        ("<object data=o.swf>t</object>", " o.swf t", "o.swf t"),
        (
            "<video src=v.mp4 poster=p.png>t</video>",
            " v.mp4 t",
            "v.mp4 t",
        ),
        ("</img src=x>rest", "rest", "rest"),
        ("<img src=x", "<img src=x", "<img src=x"),
        ("<b <img src=x>", "", ""),
        ("<b title=\">\" <img src=x>", "\" ", "\""),
        ("< b >", "", ""),
        ("a < 3", "a < 3", "a < 3"),
        ("<3 dog", "<3 dog", "<3 dog"),
        ("<img src='a>b.png'>", " a>b.png ", "a>b.png"),
        ("<img\nsrc=nl.png\n>", " nl.png ", "nl.png"),
        ("<img src=sp ace.png>", " sp ", "sp"),
        ("&lt;img src=x&gt;", "<img src=x>", "<img src=x>"),
        ("<IMG\nSRC\n=\nUP.PNG>", " UP.PNG ", "UP.PNG"),
        ("<source src=s.ogg>", " s.ogg ", "s.ogg"),
        ("<source data=d.ogg>", " d.ogg ", "d.ogg"),
        ("<img src=\"x\" SRC=\"y\">", " x ", "x"),
        ("<img src=\"x\" data=\"y\">", " x ", "x"),
        ("<img src=\"\" data=\"y\">", "  ", ""),
        ("<img src=\"\" src=\"y\">", "  ", ""),
        ("<img src data=\"\">", "  ", ""),
        ("<img src src=\"\">", "  ", ""),
        ("<img src alt=\"x\">", "", ""),
        ("<img src data=y>", " y ", "y"),
        ("<p>x</p><img src=q.png><p>y</p>", "x q.png y", "x q.png y"),
        (
            "<img src=a.png><img src=b.png>",
            " a.png  b.png ",
            "a.png  b.png",
        ),
        (
            "<div>What is <b>2+2</b>?</div>",
            "What is 2+2?",
            "What is 2+2?",
        ),
        (
            "<span style=\"color: rgb(0, 0, 0); font-family: Arial;\">text</span>",
            "text",
            "text",
        ),
        (
            "one<br>two<br/>three<br />four",
            "onetwothreefour",
            "one two three four",
        ),
        (
            "<img src=\"paste-1234.jpg\">",
            " paste-1234.jpg ",
            "paste-1234.jpg",
        ),
        ("<img src='x.jpg' width=\"100\">", " x.jpg ", "x.jpg"),
        ("<audio controls src=\"a.mp3\"></audio>", " a.mp3 ", "a.mp3"),
        ("[sound:abc.mp3]", "[sound:abc.mp3]", "abc.mp3"),
        ("<pre>code</pre>", "code", "code"),
        (
            "<img src=\"Screenshot 2024-01-01 at 10.00.00.png\">",
            " Screenshot 2024-01-01 at 10.00.00.png ",
            "Screenshot 2024-01-01 at 10.00.00.png",
        ),
        (
            "<img src=\"foo.jpg\"><br><br>answer",
            " foo.jpg answer",
            "foo.jpg   answer",
        ),
        ("<object data=\"x.swf\"></object>", " x.swf ", "x.swf"),
        ("<video src=\"v.mp4\"></video>", " v.mp4 ", "v.mp4"),
        (
            "<video><source src=\"v.webm\"></video>",
            " v.webm ",
            "v.webm",
        ),
        ("<img src=\"a.png\" alt=\"an image\">", " a.png ", "a.png"),
        (
            "<a href=\"https://x.com\"><img src=\"y.png\"></a>",
            " y.png ",
            "y.png",
        ),
        ("<ul><li>one</li><li>two</li></ul>", "onetwo", "onetwo"),
        (
            "<table><tr><td><img src=\"t.png\"></td></tr></table>",
            " t.png ",
            "t.png",
        ),
        ("<img src=\"{{Front}}\">", " {{Front}} ", "{{Front}}"),
        (
            "<img src=\"data:image/png;base64,iVBOR=\">",
            " data:image/png;base64,iVBOR= ",
            "data:image/png;base64,iVBOR=",
        ),
        ("<img src=\"café.png\">", " café.png ", "café.png"),
        ("<img src=\"a b.png\">", " a b.png ", "a b.png"),
        ("<img src=\"x\"style=\"y\">", " x ", "x"),
        ("<img class=\"x\" src=\"y.png\">", " y.png ", "y.png"),
        ("<img src=\"y.png\" class=\"x\">", " y.png ", "y.png"),
        ("<img src=\"y.png\"></img>", " y.png ", "y.png"),
        ("a<b is maths", "a<b is maths", "a<b is maths"),
        ("<span style=\"background: url(x.png)\">t</span>", "t", "t"),
        (
            "<img src=\"a.png\" title=\"it's fine\">",
            " a.png ",
            "a.png",
        ),
        ("<img src=x title=\"it's fine\">", " x ", "x"),
        ("<img src=\"a.png\" title='say \"hi\"'>", " a.png ", "a.png"),
        (
            "<div style=\"color:red\"><img src=\"z.png\"><br>tail</div>",
            " z.png tail",
            "z.png  tail",
        ),
        ("{{c1::<b>front}}</b>", "{{c1::front}}", "{{c1::front}}"),
        ("<font color=\"#ff0000\">red</font>", "red", "red"),
        ("<img src=\"<\">", " < ", "<"),
        ("<img src=\"\" alt=\"x\">", "  ", ""),
        (
            "<img\n  src=\"nl.png\"\n  alt=\"a\"\n>",
            " nl.png ",
            "nl.png",
        ),
        ("<!-- comment with <img src=c.png> -->text", "text", "text"),
        (
            "<style>.a{background:url(s.png)}</style>real",
            "real",
            "real",
        ),
        (
            "<script>if (a<b) { x = '<img src=j.png>'; }</script>real",
            "real",
            "real",
        ),
        (
            "&lt;img src=escaped.png&gt;",
            "<img src=escaped.png>",
            "<img src=escaped.png>",
        ),
        ("<b>&nbsp;</b> space", "  space", "space"),
    ];

    #[test]
    fn field_text_matches_the_previous_scanner() {
        for (input, media_text, display_text) in FIELD_TEXT {
            assert_eq!(
                strip_html_preserving_media_filenames_with(input, false),
                *media_text,
                "field text for {input:?}"
            );
            assert_eq!(
                html_to_text_line(input, true, true),
                *display_text,
                "display text for {input:?}"
            );
        }
    }

    /// Markup the hand-rolled scanner stopped reading. A quote inside an
    /// unquoted value or a solidus between the tag name and its attributes made
    /// it give up on the tag, and a stray `<` made its tag boundary swallow the
    /// media tag that followed. The tokenizer reads all three per the HTML
    /// spec, so the filename survives.
    #[test]
    fn malformed_markup_follows_the_tokenizer() {
        for (input, media_text, display_text) in [
            ("<img src=don't.png>", " don't.png ", "don't.png"),
            ("<img/src=x>", " x ", "x"),
            ("<img/ src=x>", " x ", "x"),
            ("1 < 2 <img src=x.png>", "1 < 2  x.png ", "1 < 2  x.png"),
        ] {
            assert_eq!(
                strip_html_preserving_media_filenames_with(input, false),
                media_text,
                "field text for {input:?}"
            );
            assert_eq!(
                html_to_text_line(input, true, true),
                display_text,
                "display text for {input:?}"
            );
        }
    }
}
