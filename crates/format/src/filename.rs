use std::borrow::Cow;

use percent_encoding::AsciiSet;
use percent_encoding::NON_ALPHANUMERIC;
use percent_encoding::utf8_percent_encode;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::is_nfc;

pub const MAX_MEDIA_FILENAME_LENGTH: usize = 120;

const MEDIA_NAME_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

pub fn sanitize_filename(name: &str) -> String {
    let normalized: Cow<'_, str> = if is_nfc(name) {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(name.nfc().collect())
    };
    let base = normalized.rsplit(['/', '\\']).next().unwrap_or(&normalized);
    let cleaned: String = base
        .chars()
        .filter(|character| !is_disallowed_char(*character))
        .map(|character| {
            if character == '\u{a0}' {
                ' '
            } else {
                character
            }
        })
        .collect();
    let device = append_device_suffix(&cleaned);
    let trailing = append_trailing_suffix(&device);
    truncate_filename(&trailing)
}

const fn is_disallowed_char(character: char) -> bool {
    matches!(
        character,
        '[' | ']' | '<' | '>' | ':' | '"' | '/' | '?' | '*' | '^' | '\\' | '|'
    ) || character.is_ascii_control()
}

fn append_device_suffix(name: &str) -> String {
    let (stem, extension) = name.split_once('.').unwrap_or((name, ""));
    let device = stem.to_ascii_uppercase();
    let reserved = matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (device.len() == 4
            && (device.starts_with("COM") || device.starts_with("LPT"))
            && device.as_bytes().get(3).is_some_and(u8::is_ascii_digit)
            && device.as_bytes().get(3) != Some(&b'0'));
    if reserved {
        if extension.is_empty() {
            format!("{name}_")
        } else {
            format!("{stem}_.{extension}")
        }
    } else {
        name.to_owned()
    }
}

fn append_trailing_suffix(name: &str) -> String {
    if name.ends_with('.') || name.ends_with(' ') {
        format!("{name}_")
    } else {
        name.to_owned()
    }
}

fn truncate_filename(name: &str) -> String {
    if name.len() <= MAX_MEDIA_FILENAME_LENGTH {
        return name.to_owned();
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, extension),
        _ => (name, ""),
    };
    let ext = truncate_boundary(extension, 10);
    let stem_length = MAX_MEDIA_FILENAME_LENGTH
        .saturating_sub(ext.len())
        .saturating_sub(if ext.is_empty() { 1 } else { 2 });
    let base = truncate_boundary(stem, stem_length);
    let mut output = if ext.is_empty() {
        base.to_owned()
    } else {
        format!("{base}.{ext}")
    };
    if output.ends_with('.') || output.ends_with(' ') {
        output.push('_');
    }
    output
}

pub fn truncate_boundary(value: &str, maximum: usize) -> &str {
    if value.len() <= maximum {
        return value;
    }
    let mut end = maximum;
    while !value.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    value.get(..end).unwrap_or_default()
}

pub fn percent_encode(value: &str) -> String {
    utf8_percent_encode(value, MEDIA_NAME_SET).to_string()
}
