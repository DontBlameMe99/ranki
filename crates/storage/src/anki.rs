use std::convert::Infallible;
use std::ops::Range;
use std::process;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use html5gum::Span;
use html5gum::Tokenizer;
use html5gum::emitters::callback::{CallbackEmitter, CallbackEvent};
use ranki_model::FIELD_SEPARATOR;
use ranki_model::Id;
use ranki_model::StoreError;
use sha1::Digest;
use sha1::Sha1;
use unicode_normalization::UnicodeNormalization;

use crate::entities;

#[must_use]
pub fn decode_deck_name(name: &str) -> String {
    name.replace('\u{001f}', "::")
}
#[must_use]
pub fn encode_deck_name(name: &str) -> String {
    name.replace("::", "\u{001f}")
}
#[must_use]
pub fn normal_deck_kind(config_id: i64) -> Vec<u8> {
    let mut normal = vec![0x08];
    append_varint(&mut normal, u64::try_from(config_id).unwrap_or(1));
    let mut bytes = vec![0x0a];
    append_varint(&mut bytes, u64::try_from(normal.len()).unwrap_or(2));
    bytes.extend_from_slice(&normal);
    bytes
}
#[must_use]
pub fn deck_kind_config_id(kind: &[u8]) -> Option<i64> {
    let normal = protobuf_bytes(kind, 1)?;
    i64::try_from(protobuf_varint(&normal, 1)?).ok()
}

// Fields join and split on the unit separator, so a field list with no separator comes back whole.
pub fn encode_fields(fields: &[String]) -> String {
    fields.join(&FIELD_SEPARATOR.to_string())
}
pub fn decode_fields(flds: &str) -> Vec<String> {
    flds.split(FIELD_SEPARATOR).map(ToOwned::to_owned).collect()
}
pub fn encode_tags(tags: &[String]) -> String {
    if tags.is_empty() {
        String::new()
    } else {
        format!(" {} ", tags.join(" "))
    }
}
pub fn decode_tags(tags: &str) -> Vec<String> {
    tags.split([' ', '\u{3000}'])
        .filter(|tag| !tag.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}
#[must_use]
pub fn sort_field(fields: &[String], index: usize) -> String {
    sort_field_with(fields, index, true)
}
pub fn sort_field_with(
    fields: &[String],
    index: usize,
    normalize_text: bool,
) -> String {
    let field = fields.get(index).map_or("", String::as_str);
    strip_html_preserving_media_filenames_with(field, normalize_text)
}
#[must_use]
pub fn checksum(field: &str) -> i32 {
    checksum_with(field, true)
}
pub fn checksum_with(field: &str, normalize_text: bool) -> i32 {
    let text =
        strip_html_preserving_media_filenames_with(field, normalize_text);
    checksum_text(&text)
}
#[must_use]
pub fn checksum_and_sort_field(field: &str) -> (i64, String) {
    let text = strip_html_preserving_media_filenames_with(field, true);
    (i64::from(checksum_text(&text)) & i64::from(u32::MAX), text)
}
#[must_use]
pub fn stripped_field(field: &str, normalize_text: bool) -> String {
    strip_html_preserving_media_filenames_with(field, normalize_text)
}
#[must_use]
pub fn csum_value(checksum: i32) -> i64 {
    i64::from(checksum) & i64::from(u32::MAX)
}
#[must_use]
pub fn legacy_field_text(field: &str) -> String {
    decode_entities(&remove_tags(field))
}
#[must_use]
pub fn legacy_checksum(field: &str) -> i32 {
    checksum_text(&legacy_field_text(field))
}
fn checksum_text(text: &str) -> i32 {
    let digest = Sha1::digest(text.as_bytes());
    let bytes = digest.get(..4).unwrap_or_default();
    let unsigned = u32::from_be_bytes([
        bytes.first().copied().unwrap_or(0),
        bytes.get(1).copied().unwrap_or(0),
        bytes.get(2).copied().unwrap_or(0),
        bytes.get(3).copied().unwrap_or(0),
    ]);
    signed_i32(unsigned)
}
#[cfg(test)]
mod tests {
    use super::checksum;
    use super::sort_field;
    #[test]
    fn checksums_and_sort_fields_follow_anki_stripping() {
        let fields = vec![
            String::from("a<br>b"),
            String::from("[sound:x]"),
            String::from("<img src=\"sound.png\">y"),
            String::from("a&nbsp;b"),
        ];
        assert_eq!(sort_field(&fields, 0), "ab");
        assert_eq!(sort_field(&fields, 1), "[sound:x]");
        assert_eq!(sort_field(&fields, 2), " sound.png y");
        assert_eq!(sort_field(&fields, 3), "a b");
        assert_eq!(checksum("a<br>b"), checksum("ab"));
        assert_ne!(checksum("[sound:x]"), checksum("x"));
        assert_eq!(
            checksum("<img src=\"sound.png\">y"),
            checksum(" sound.png y")
        );
        assert_ne!(
            checksum("<img src=\"sound.png\">y"),
            checksum("sound.png y")
        );
    }
}

pub fn normalize_field(field: &mut String, normalize_text: bool) {
    if field.chars().any(invalid_char_for_field) {
        field.retain(|character| !invalid_char_for_field(character));
    }
    if normalize_text && !unicode_normalization::is_nfc(field) {
        *field = field.nfc().collect();
    }
}
const fn invalid_char_for_field(character: char) -> bool {
    character.is_ascii_control() && character != '\n' && character != '\t'
}
#[must_use]
pub fn html_to_text_line(html: &str) -> String {
    let mut field = html.to_owned();
    normalize_field(&mut field, true);
    let spaced = replace_persistent_spacers(&field);
    let plain = remove_type_tags(&spaced);
    let with_sound = replace_sound_tags(&plain, true);
    strip_html_preserving_media_filenames(&with_sound)
        .trim()
        .to_owned()
}
/// Printable ASCII with no markup, entity, or media marker: the
/// range where normalization and stripping are all identity passes.
fn is_plain_ascii(html: &str) -> bool {
    html.bytes().all(|byte| {
        (b' '..=b'~').contains(&byte) && !matches!(byte, b'<' | b'&')
    })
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
    // Plain printable ASCII has nothing to normalize, tag, decode, or
    // replace: every pass below is the identity on it, so skip building
    // the five intermediate strings and the tokenizer.
    if is_plain_ascii(html) {
        return html.to_owned();
    }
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
        if let Some(length) = spacer_length(rest) {
            output.push(' ');
            rest = rest.get(length..).unwrap_or("");
            continue;
        }
        output.push(character);
        rest = rest.get(character.len_utf8()..).unwrap_or("");
    }
    output
}
fn spacer_length(rest: &str) -> Option<usize> {
    if rest.starts_with('\n') {
        return Some(1);
    }
    br_spacer_len(rest).or_else(|| starts_with_ci(rest, "<div>").then_some(5))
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
        let Some(end) = after_open.find(']') else {
            output.push_str(tail);
            return output;
        };
        let (filename, after) = after_open.split_at(end);
        push_sound_filename(&mut output, filename, preserve_filename);
        rest = after.get(1..).unwrap_or("");
    }
    output.push_str(rest);
    output
}
fn push_sound_filename(
    output: &mut String,
    filename: &str,
    preserve_filename: bool,
) {
    if preserve_filename {
        output.push_str(filename);
    }
}
const MEDIA_TAGS: [&[u8]; 5] =
    [b"img", b"audio", b"video", b"object", b"source"];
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
                self.open_start_tag(name, span);
            }
            CallbackEvent::AttributeName { name } => {
                self.attribute_name(name, span);
            }
            CallbackEvent::AttributeValue { .. } => {
                self.attribute_value(span);
            }
            CallbackEvent::CloseStartTag { .. } => {
                self.close_start_tag(span);
            }
            CallbackEvent::EndTag { .. }
            | CallbackEvent::String { .. }
            | CallbackEvent::Comment { .. }
            | CallbackEvent::Doctype { .. }
            | CallbackEvent::ProcessingInstruction { .. }
            | CallbackEvent::Error(_) => {}
        }
    }
    fn open_start_tag(&mut self, name: &[u8], span: Span<usize>) {
        self.accepting = false;
        self.tag = MEDIA_TAGS.contains(&name).then_some(MediaTag {
            start: span.start,
            reference: false,
            value: None,
        });
    }
    fn attribute_name(&mut self, name: &[u8], span: Span<usize>) {
        self.accepting = false;
        let Some(tag) = self.tag.as_mut() else {
            return;
        };
        let is_reference = name == b"src" || name == b"data";
        if is_reference && !tag.reference && assigned(self.html, span.end) {
            tag.reference = true;
            self.accepting = true;
        }
    }
    const fn attribute_value(&mut self, span: Span<usize>) {
        if let Some(tag) = self.tag.as_mut()
            && self.accepting
            && tag.value.is_none()
        {
            tag.value = Some(span);
        }
        self.accepting = false;
    }
    fn close_start_tag(&mut self, span: Span<usize>) {
        if let Some(tag) = self.tag.take() {
            self.push(tag, span.end);
        }
    }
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
fn filename(html: &str, tag: MediaTag) -> Option<&str> {
    if !tag.reference {
        return None;
    }
    tag.value
        .map_or(Some(""), |value| html.get(value.start..value.end))
}
fn assigned(html: &str, name_end: usize) -> bool {
    html.get(name_end..)
        .unwrap_or("")
        .trim_start()
        .starts_with('=')
}
pub fn remove_tags(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('<') {
        let (prefix, tail) = rest.split_at(start);
        output.push_str(prefix);
        let lowered = tail.to_ascii_lowercase();
        if let Some(length) = raw_text_skip_len(&lowered) {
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
fn raw_text_skip_len(lowered: &str) -> Option<usize> {
    for (open, close) in [
        ("<!--", "-->"),
        ("<style", "</style>"),
        ("<script", "</script>"),
    ] {
        if lowered.starts_with(open) {
            return lowered
                .find(close)
                .map(|end| end.saturating_add(close.len()));
        }
    }
    None
}
pub fn decode_entities(input: &str) -> String {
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
            output.push(decoded);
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
    entities::named(entity)
        .and_then(|value| value.chars().next())
        .map(|character| {
            if character == '\u{a0}' {
                ' '
            } else {
                character
            }
        })
}
#[cfg(test)]
mod recorded {
    use super::html_to_text_line;
    use super::strip_html_preserving_media_filenames_with;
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
                html_to_text_line(input),
                *display_text,
                "display text for {input:?}"
            );
        }
    }
}

pub const fn signed_i32(unsigned: u32) -> i32 {
    i32::from_le_bytes(unsigned.to_le_bytes())
}
#[must_use]
pub fn protobuf_unknown_fields(bytes: &[u8], known: &[u32]) -> Vec<u8> {
    let mut result = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let start = pos;
        let Some(tag) = read_varint(bytes, &mut pos) else {
            break;
        };
        let field = u32::try_from(tag >> 3).unwrap_or_default();
        let chunk_end = match tag & 7 {
            0 => read_varint(bytes, &mut pos).map(|_| pos),
            1 => pos.checked_add(8),
            2 => read_varint(bytes, &mut pos)
                .and_then(|length| usize::try_from(length).ok())
                .and_then(|length| pos.checked_add(length)),
            5 => pos.checked_add(4),
            _ => None,
        };
        let Some(bound_end) = chunk_end.filter(|bound| *bound <= bytes.len())
        else {
            break;
        };
        pos = bound_end;
        if field != 255
            && !known.contains(&field)
            && let Some(chunk) = bytes.get(start..pos)
        {
            result.extend_from_slice(chunk);
        }
    }
    result
}
pub fn as_u32(value: i64) -> Result<u32, StoreError> {
    u32::try_from(value).map_err(|_| {
        StoreError::InvalidData(format!("value out of range: {value}"))
    })
}
pub fn as_u16(value: i64) -> Result<u16, StoreError> {
    u16::try_from(value).map_err(|_| {
        StoreError::InvalidData(format!("value out of range: {value}"))
    })
}
fn varint_field(bytes: &mut Vec<u8>, field: u32, value: u64) {
    let tag = u64::from(field).checked_shl(3).unwrap_or(0);
    append_varint(bytes, tag);
    append_varint(bytes, value);
}
fn bytes_field(bytes: &mut Vec<u8>, field: u32, value: &[u8]) {
    let tag = u64::from(field).checked_shl(3).unwrap_or(0) | 2;
    append_varint(bytes, tag);
    append_varint(bytes, u64::try_from(value.len()).unwrap_or(0));
    bytes.extend_from_slice(value);
}
pub fn append_varint(bytes: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        let byte = u8::try_from(value & 0x7f).unwrap_or(0) | 0x80;
        bytes.push(byte);
        value >>= 7;
    }
    bytes.push(u8::try_from(value & 0x7f).unwrap_or(0));
}
type Field = (u64, u64, Range<usize>);
struct Fields<'a> {
    bytes: &'a [u8],
    pos: usize,
}
impl<'a> Fields<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }
    const fn stop(&mut self) -> Option<Field> {
        self.pos = self.bytes.len();
        None
    }
}
impl Iterator for Fields<'_> {
    type Item = Field;
    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.bytes.len() {
            return None;
        }
        let Some(tag) = read_varint(self.bytes, &mut self.pos) else {
            return self.stop();
        };
        let (field, wire) = (tag >> 3, tag & 7);
        let payload_start = self.pos;
        let Some(range) = self.payload(wire, payload_start) else {
            return self.stop();
        };
        self.pos = range.end;
        Some((field, wire, range))
    }
}
impl Fields<'_> {
    fn payload(
        &mut self,
        wire: u64,
        payload_start: usize,
    ) -> Option<Range<usize>> {
        match wire {
            0 => {
                read_varint(self.bytes, &mut self.pos)?;
                Some(payload_start..self.pos)
            }
            1 => {
                let end = self.pos.checked_add(8)?;
                Some(payload_start..end)
            }
            2 => {
                let raw_length = read_varint(self.bytes, &mut self.pos)?;
                let length = usize::try_from(raw_length).ok()?;
                let start = self.pos;
                let end = self.pos.checked_add(length)?;
                Some(start..end)
            }
            5 => {
                let end = self.pos.checked_add(4)?;
                Some(payload_start..end)
            }
            _ => None,
        }
    }
}
pub fn protobuf_string(bytes: &[u8], wanted: u32) -> Option<String> {
    protobuf_bytes(bytes, wanted)
        .and_then(|value| String::from_utf8(value).ok())
}
pub fn proto_bool(bytes: &[u8], field: u32) -> bool {
    protobuf_varint(bytes, field).unwrap_or_default() != 0
}
pub fn proto_u32(bytes: &[u8], field: u32) -> Option<u32> {
    protobuf_varint(bytes, field).and_then(|value| u32::try_from(value).ok())
}
pub fn proto_i64(bytes: &[u8], field: u32) -> Option<i64> {
    protobuf_varint(bytes, field).and_then(|value| i64::try_from(value).ok())
}
pub fn protobuf_varint(bytes: &[u8], wanted: u32) -> Option<u64> {
    let wanted_field = u64::from(wanted);
    for (field, wire, range) in Fields::new(bytes) {
        if field == wanted_field && wire == 0 {
            let mut pos = 0usize;
            return read_varint(bytes.get(range)?, &mut pos);
        }
    }
    None
}
#[must_use]
pub fn protobuf_floats(bytes: &[u8], wanted: u32) -> Vec<f32> {
    let wanted_field = u64::from(wanted);
    let mut result = Vec::new();
    for (field, wire, range) in Fields::new(bytes) {
        if field != wanted_field || !matches!(wire, 2 | 5) {
            continue;
        }
        let Some(slice) = bytes.get(range) else {
            break;
        };
        push_floats(&mut result, slice);
    }
    result
}
fn push_floats(result: &mut Vec<f32>, bytes: &[u8]) {
    if !bytes.len().is_multiple_of(4) {
        return;
    }
    let (chunks, _) = bytes.as_chunks::<4>();
    for &[a, b, c, d] in chunks {
        result.push(f32::from_le_bytes([a, b, c, d]));
    }
}
#[must_use]
pub fn protobuf_bytes(bytes: &[u8], wanted: u32) -> Option<Vec<u8>> {
    let wanted_field = u64::from(wanted);
    for (field, wire, range) in Fields::new(bytes) {
        if field == wanted_field && wire == 2 {
            return bytes.get(range).map(ToOwned::to_owned);
        }
    }
    None
}
#[must_use]
pub fn protobuf_messages(bytes: &[u8], wanted: u32) -> Vec<Vec<u8>> {
    let wanted_field = u64::from(wanted);
    let mut messages = Vec::new();
    for (field, wire, range) in Fields::new(bytes) {
        if field != wanted_field || wire != 2 {
            continue;
        }
        let Some(message) = bytes.get(range) else {
            break;
        };
        messages.push(message.to_vec());
    }
    messages
}
#[must_use]
pub fn protobuf_varints(bytes: &[u8], wanted: u32) -> Vec<u64> {
    let wanted_field = u64::from(wanted);
    let mut values = Vec::new();
    for (field, wire, range) in Fields::new(bytes) {
        if field != wanted_field || !matches!(wire, 0 | 2) {
            continue;
        }
        let Some(raw) = bytes.get(range) else {
            break;
        };
        let ok = if wire == 0 {
            push_single_varint(&mut values, raw)
        } else {
            push_packed_varints(&mut values, raw)
        };
        if !ok {
            break;
        }
    }
    values
}
fn push_single_varint(values: &mut Vec<u64>, payload: &[u8]) -> bool {
    let mut offset = 0usize;
    let Some(value) = read_varint(payload, &mut offset) else {
        return false;
    };
    values.push(value);
    true
}
fn push_packed_varints(values: &mut Vec<u64>, raw: &[u8]) -> bool {
    let mut offset = 0usize;
    while offset < raw.len() {
        let Some(value) = read_varint(raw, &mut offset) else {
            return false;
        };
        values.push(value);
    }
    true
}
#[must_use]
pub fn protobuf_f32(bytes: &[u8], wanted: u32) -> Option<f32> {
    let wanted_field = u64::from(wanted);
    for (field, wire, range) in Fields::new(bytes) {
        if field == wanted_field && wire == 5 {
            let raw = bytes.get(range)?;
            let array: [u8; 4] = raw.try_into().ok()?;
            return Some(f32::from_le_bytes(array));
        }
    }
    None
}
#[must_use]
pub fn protobuf_f32s(bytes: &[u8], wanted: u32) -> Vec<f32> {
    let wanted_field = u64::from(wanted);
    let mut values = Vec::new();
    for (field, wire, range) in Fields::new(bytes) {
        if field != wanted_field || !matches!(wire, 0 | 2 | 5) {
            continue;
        }
        if !matches!(wire, 2 | 5) {
            continue;
        }
        let Some(raw) = bytes.get(range) else {
            break;
        };
        if wire == 5 {
            push_single_f32(&mut values, raw);
        } else {
            push_packed_f32s(&mut values, raw);
        }
    }
    values
}
fn push_single_f32(values: &mut Vec<f32>, raw: &[u8]) {
    if let Ok(array) = raw.try_into() {
        values.push(f32::from_le_bytes(array));
    }
}
fn push_packed_f32s(values: &mut Vec<f32>, raw: &[u8]) {
    values.extend(
        raw.as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_le_bytes(*chunk)),
    );
}
pub fn put_varint(bytes: &mut Vec<u8>, field: u32, value: u64) {
    varint_field(bytes, field, value);
}
pub fn put_bytes(bytes: &mut Vec<u8>, field: u32, value: &[u8]) {
    bytes_field(bytes, field, value);
}
pub fn put_f32(bytes: &mut Vec<u8>, field: u32, value: f32) {
    let tag = u64::from(field)
        .checked_shl(3)
        .unwrap_or(0)
        .checked_add(5)
        .unwrap_or(5);
    append_varint(bytes, tag);
    bytes.extend_from_slice(&value.to_le_bytes());
}
pub fn put_f32s(bytes: &mut Vec<u8>, field: u32, values: &[f32]) {
    if values.is_empty() {
        return;
    }
    let mut payload = Vec::with_capacity(values.len().saturating_mul(4));
    for value in values {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    put_bytes(bytes, field, &payload);
}
pub fn read_varint(bytes: &[u8], pos: &mut usize) -> Option<u64> {
    let mut result = 0u64;
    let mut shift = 0u32;
    loop {
        let byte = *bytes.get(*pos)?;
        *pos = pos.checked_add(1)?;
        result |= u64::from(byte & 0x7f).checked_shl(shift)?;
        if byte & 0x80 == 0 {
            return Some(result);
        }
        shift = shift.checked_add(7)?;
    }
}
#[cfg(test)]
mod characterization_tests {
    use super::protobuf_bytes;
    use super::protobuf_f32;
    use super::protobuf_f32s;
    use super::protobuf_floats;
    use super::protobuf_messages;
    use super::protobuf_string;
    use super::protobuf_varint;
    use super::protobuf_varints;
    const TRUNCATED_LD: &[u8] =
        &[0x0a, 3, b'a', b'b', b'c', 0x12, 5, b'x', b'y'];
    const TRUNCATED_FIXED32: &[u8] =
        &[0x0d, 0x00, 0x00, 0xc0, 0x3f, 0x15, 0x00, 0x00];
    const TRUNCATED_VARINT: &[u8] = &[0x08, 42, 0x10, 0x80];
    #[test]
    fn truncated_tails_keep_the_valid_prefix() {
        assert_eq!(protobuf_bytes(TRUNCATED_LD, 1), Some(b"abc".to_vec()));
        assert_eq!(protobuf_bytes(TRUNCATED_LD, 2), None);
        assert_eq!(protobuf_string(TRUNCATED_LD, 1), Some("abc".to_owned()));
        assert_eq!(protobuf_string(TRUNCATED_LD, 2), None);
        assert_eq!(protobuf_messages(TRUNCATED_LD, 1), [b"abc".to_vec()]);
        assert_eq!(protobuf_messages(TRUNCATED_LD, 2), [] as [Vec<u8>; 0]);
        assert_eq!(protobuf_f32(TRUNCATED_FIXED32, 1), Some(1.5));
        assert_eq!(protobuf_f32(TRUNCATED_FIXED32, 2), None);
        assert_eq!(protobuf_floats(TRUNCATED_FIXED32, 1), [1.5]);
        assert_eq!(protobuf_floats(TRUNCATED_FIXED32, 2), [] as [f32; 0]);
        assert_eq!(protobuf_f32s(TRUNCATED_FIXED32, 1), [1.5]);
        assert_eq!(protobuf_f32s(TRUNCATED_FIXED32, 2), [] as [f32; 0]);
        assert_eq!(protobuf_varint(TRUNCATED_VARINT, 1), Some(42));
        assert_eq!(protobuf_varint(TRUNCATED_VARINT, 2), None);
        let repeated = [0x08, 1, 0x08, 0x80];
        assert_eq!(protobuf_varints(&repeated, 1), [1]);
    }
    #[test]
    fn packed_inner_truncation() {
        let varints = [0x0a, 3, 1, 0x80, 0x80];
        assert_eq!(protobuf_varints(&varints, 1), [1]);
        let floats = [0x0a, 6, 0x00, 0x00, 0xc0, 0x3f, 0x00, 0x00];
        assert_eq!(protobuf_floats(&floats, 1), [] as [f32; 0]);
        assert_eq!(protobuf_f32s(&floats, 1), [1.5]);
    }
}

static GUID_SEQUENCE: AtomicU64 = AtomicU64::new(0);
const BASE91: &[u8; 91] =
    b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!#$%&()*+,-./:;<=>?@[]^_`{|}~";
pub fn now_secs() -> Result<i64, StoreError> {
    let millis = now_ms()?;
    millis
        .checked_div(1000)
        .ok_or_else(|| StoreError::Backend("invalid clock".into()))
}
pub fn now_ms() -> Result<i64, StoreError> {
    ranki_model::now_ms().map_err(|clock_error| match clock_error {
        ranki_model::ClockError::BeforeEpoch(error) => {
            StoreError::Backend(format!("system clock: {error}"))
        }
        ranki_model::ClockError::OutOfRange => {
            StoreError::Backend("clock overflow".into())
        }
    })
}
pub fn local_minutes_west(now_secs: i64) -> Result<i32, StoreError> {
    let stamp =
        chrono::DateTime::from_timestamp(now_secs, 0).ok_or_else(|| {
            StoreError::InvalidData(format!("invalid timestamp: {now_secs}"))
        })?;
    Ok(stamp
        .with_timezone(&chrono::Local)
        .offset()
        .utc_minus_local()
        .div_euclid(60))
}
pub fn local_day(now_secs: i64) -> Result<i64, StoreError> {
    let stamp =
        chrono::DateTime::from_timestamp(now_secs, 0).ok_or_else(|| {
            StoreError::InvalidData(format!("invalid timestamp: {now_secs}"))
        })?;
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1)
        .ok_or_else(|| StoreError::Backend("invalid epoch".into()))?;
    Ok(stamp
        .with_timezone(&chrono::Local)
        .date_naive()
        .signed_duration_since(epoch)
        .num_days())
}
pub fn next_id() -> Result<Id, StoreError> {
    Ok(ranki_model::next_id(now_ms()?))
}
pub fn guid(id: Id) -> Result<String, StoreError> {
    let duration = ranki_model::unix_duration().map_err(|error| {
        StoreError::Backend(format!("system clock: {error}"))
    })?;
    let nanos = duration
        .as_secs()
        .wrapping_mul(1_000_000_000)
        .wrapping_add(u64::from(duration.subsec_nanos()));
    let seed = nanos
        ^ u64::from(process::id()).rotate_left(32)
        ^ u64::try_from(id).unwrap_or_default().rotate_left(17)
        ^ GUID_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    Ok(anki_base91(seed))
}
fn anki_base91(mut value: u64) -> String {
    let mut reversed = String::new();
    while value > 0 {
        let digit = usize::try_from(value % 91).unwrap_or(0);
        reversed.push(char::from(BASE91.get(digit).copied().unwrap_or(b'?')));
        value /= 91;
    }
    reversed.chars().rev().collect()
}
