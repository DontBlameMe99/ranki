//! Field text: separators, sort fields, checksums and normalization.

use super::html::decode_entities;
use super::html::remove_tags;
use super::html::strip_html_preserving_media_filenames_with;
use super::proto::signed_i32;
use ranki_model::FIELD_SEPARATOR;
use sha1::Digest;
use sha1::Sha1;
use unicode_normalization::UnicodeNormalization;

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

/// Anki strips HTML and resolves entities before computing sort fields and checksums.
#[must_use]
pub fn sort_field(fields: &[String], index: usize) -> String {
    sort_field_with(fields, index, true)
}

/// Computes a sort field with explicit note-text normalization.
pub fn sort_field_with(
    fields: &[String],
    index: usize,
    normalize_text: bool,
) -> String {
    let field = fields.get(index).map_or("", String::as_str);
    strip_html_preserving_media_filenames_with(field, normalize_text)
}

/// Computes the first-field checksum used by Anki.
#[must_use]
pub fn checksum(field: &str) -> i32 {
    checksum_with(field, true)
}

/// Computes a checksum with explicit note-text normalization.
pub fn checksum_with(field: &str, normalize_text: bool) -> i32 {
    let text =
        strip_html_preserving_media_filenames_with(field, normalize_text);
    checksum_text(&text)
}

/// Computes the stored checksum and the sort field of the first field from
/// one strip, for callers that need both.
#[must_use]
pub fn checksum_and_sort_field(field: &str) -> (i64, String) {
    let text = strip_html_preserving_media_filenames_with(field, true);
    (i64::from(checksum_text(&text)) & i64::from(u32::MAX), text)
}

/// The sort-field text of one field, normalized like [`sort_field_with`].
#[must_use]
pub fn stripped_field(field: &str, normalize_text: bool) -> String {
    strip_html_preserving_media_filenames_with(field, normalize_text)
}

#[must_use]
pub fn csum_value(checksum: i32) -> i64 {
    i64::from(checksum) & i64::from(u32::MAX)
}

/// Text used by the checksum algorithm stored before this change.
#[must_use]
pub fn legacy_field_text(field: &str) -> String {
    decode_entities(&remove_tags(field))
}

/// Checksum of a field saved by the previous storage version.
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

/// Removes the control characters Anki rejects and optionally normalizes NFC.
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

    // Fields join and split on the unit separator, so any field list whose
    // fields carry no separator comes back whole (14717a69 package
    // round trips).
}
