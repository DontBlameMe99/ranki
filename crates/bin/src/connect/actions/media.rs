//! Media attachments: staging, publication, rollback, and filenames.

use std::fmt;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

use base64::Engine as _;
use base64::alphabet;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::GeneralPurpose;
use base64::engine::general_purpose::GeneralPurposeConfig;
use ranki_model::Id;
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use crate::connect::params::param_str;
use crate::connect::rpc::RpcError;

pub struct MediaAttachment {
    filename: String,
    bytes: Vec<u8>,
    marker: String,
    field_indices: Vec<usize>,
}

fn field_indices(
    targets: &[Value],
    field_names: &[String],
) -> Result<Vec<usize>, RpcError> {
    let mut indices = Vec::new();
    for target in targets {
        let name = target.as_str().ok_or("invalid parameter: media field")?;
        if let Some(index) = field_names
            .iter()
            .position(|field| field.eq_ignore_ascii_case(name))
        {
            indices.push(index);
        }
    }
    Ok(indices)
}

#[expect(
    clippy::excessive_nesting,
    reason = "media attachment parsing mirrors AnkiConnect's nested option shape"
)]
pub fn prepare_media(
    note: &Value,
    field_names: &[String],
) -> Result<Vec<MediaAttachment>, RpcError> {
    let mut attachments = Vec::new();
    for (key, is_picture) in
        [("audio", false), ("video", false), ("picture", true)]
    {
        let Some(value) = note.get(key) else {
            continue;
        };
        let entries: Vec<&Value> = value
            .as_array()
            .map_or_else(|| vec![value], |array| array.iter().collect());
        for entry in entries {
            let filename = param_str(entry, "filename")?;
            let targets = entry
                .get("fields")
                .and_then(Value::as_array)
                .ok_or("invalid parameter: media fields")?;
            if targets.is_empty() {
                continue;
            }
            let bytes = if let Some(data) =
                entry.get("data").and_then(Value::as_str)
            {
                decode_base64(data)?
            } else if let Some(path) = entry.get("path").and_then(Value::as_str)
            {
                fs::read(path)
                    .map_err(|error| format!("cannot read media: {error}"))?
            } else {
                return Err(
                    "media requires a \"data\" or \"path\" field".into()
                );
            };
            let safe_filename = safe_media_filename(filename)?;
            let marker = if is_picture {
                format!(
                    "<img src=\"{}\">",
                    escape_html_attribute(&safe_filename)
                )
            } else {
                format!("[sound:{safe_filename}]")
            };
            let field_indices = field_indices(targets, field_names)?;
            attachments.push(MediaAttachment {
                filename: safe_filename,
                bytes,
                marker,
                field_indices,
            });
        }
    }
    Ok(attachments)
}

#[expect(
    clippy::excessive_nesting,
    reason = "each attachment may target several fields"
)]
pub fn apply_media(attachments: &[MediaAttachment], fields: &mut [String]) {
    for attachment in attachments {
        for index in &attachment.field_indices {
            if let Some(value) = fields.get_mut(*index) {
                value.push_str(&attachment.marker);
            }
        }
    }
}

fn create_stage_dir(media_dir: &Path) -> Result<PathBuf, RpcError> {
    tempfile::Builder::new()
        .prefix(".ranki-stage-")
        .tempdir_in(media_dir)
        // Publication and rollback remove the stage directory by path, so the
        // caller owns the cleanup.
        .map(tempfile::TempDir::keep)
        .map_err(|error| {
            format!("cannot create media staging directory: {error}").into()
        })
}

pub fn stage_media(
    attachments: &[MediaAttachment],
    media_dir: &Path,
) -> Result<(PathBuf, Vec<PathBuf>), RpcError> {
    if attachments.is_empty() {
        return Ok((PathBuf::new(), Vec::new()));
    }
    fs::create_dir_all(media_dir)
        .map_err(|error| format!("cannot create media directory: {error}"))?;
    let stage = create_stage_dir(media_dir)?;
    let mut staged = Vec::new();
    for (index, attachment) in attachments.iter().enumerate() {
        let path = stage.join(index.to_string());
        if let Err(error) = fs::write(&path, &attachment.bytes) {
            cleanup_stage(&stage);
            return Err(format!("cannot stage media: {error}").into());
        }
        staged.push(path);
    }
    Ok((stage, staged))
}

pub struct PublishedMedia {
    stage: PathBuf,
    backups: Vec<(PathBuf, Option<PathBuf>)>,
}

#[expect(
    clippy::excessive_nesting,
    reason = "media publication backs up each existing target before replacing it"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "publication needs attachments, staged files, and both directories"
)]
pub fn publish_media(
    attachments: &[MediaAttachment],
    staged: &[PathBuf],
    stage: &Path,
    media_dir: &Path,
) -> Result<PublishedMedia, RpcError> {
    let mut published = PublishedMedia {
        stage: stage.to_path_buf(),
        backups: Vec::new(),
    };
    for (index, (attachment, path)) in
        attachments.iter().zip(staged).enumerate()
    {
        let target = media_dir.join(&attachment.filename);
        if target.is_dir() {
            let detail = rollback_media(&published).err().unwrap_or_default();
            return Err(format!(
                "cannot write media: target is a directory; {detail}"
            )
            .into());
        }
        let backup = if target.exists() {
            let backup_path = stage.join(format!("backup-{index}"));
            if let Err(error) = fs::rename(&target, &backup_path) {
                let detail =
                    rollback_media(&published).err().unwrap_or_default();
                return Err(
                    format!("cannot back up media: {error}; {detail}").into()
                );
            }
            Some(backup_path)
        } else {
            None
        };
        if let Err(error) = fs::rename(path, &target) {
            if let Some(backup_path) = &backup {
                let _ = fs::rename(backup_path, &target);
            }
            let detail = rollback_media(&published).err().unwrap_or_default();
            return Err(format!("cannot write media: {error}; {detail}").into());
        }
        published.backups.push((target, backup));
    }
    Ok(published)
}

pub fn rollback_media(published: &PublishedMedia) -> Result<(), String> {
    let mut errors = Vec::new();
    for (target, backup) in published.backups.iter().rev() {
        if target.is_file()
            && let Err(error) = fs::remove_file(target)
        {
            errors.push(format!("remove {}: {error}", target.display()));
        }
        if let Some(backup_path) = backup
            && let Err(error) = fs::rename(backup_path, target)
        {
            errors.push(format!("restore {}: {error}", target.display()));
        }
    }
    if let Err(error) = cleanup_stage_result(&published.stage) {
        errors.push(error);
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

pub fn media_cleanup_error(
    error: impl fmt::Display,
    note_id: Option<Id>,
) -> RpcError {
    let note =
        note_id.map_or_else(|| String::from("unknown"), |id| id.to_string());
    format!(
        "{error}; note was created but media cleanup failed (note id: {note})"
    )
    .into()
}

pub fn finish_media(published: &PublishedMedia) -> Result<(), RpcError> {
    cleanup_stage_result(&published.stage).map_err(RpcError::from)
}

pub fn cleanup_stage(stage: &Path) {
    let _ = cleanup_stage_result(stage);
}

fn cleanup_stage_result(stage: &Path) -> Result<(), String> {
    if stage.as_os_str().is_empty() || !stage.exists() {
        return Ok(());
    }
    fs::remove_dir_all(stage)
        .map_err(|error| format!("remove {}: {error}", stage.display()))
}

fn safe_media_filename(filename: &str) -> Result<String, RpcError> {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    let stripped: String = base
        .chars()
        .filter(|character| {
            !character.is_ascii_control()
                && !matches!(
                    character,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                )
        })
        .collect();
    let safe: String = stripped.nfc().collect();
    if safe.is_empty() || safe == "." || safe == ".." {
        return Err(format!("invalid media filename: {filename}").into());
    }
    Ok(safe)
}

fn escape_html_attribute(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

/// Clients send canonical padding, but unpadded input was always accepted,
/// so the padding mode stays indifferent. Unlike the old loop, a final group
/// with non-zero trailing bits is now rejected.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

fn decode_base64(input: &str) -> Result<Vec<u8>, RpcError> {
    let encoded: String = input
        .chars()
        .filter(|character| !matches!(character, ' ' | '\n' | '\r' | '\t'))
        .collect();
    BASE64
        .decode(encoded)
        .map_err(|_| RpcError::from("invalid base64 media data"))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use ranki_model::Store;
    use serde_json::json;

    use crate::connect::test_support::add_card;
    use crate::connect::test_support::call_media;
    use crate::connect::test_support::fixture;
    use crate::connect::test_support::note;

    #[test]
    fn add_note_attaches_media_bytes_and_references() {
        let (dir, mut store) = fixture();
        let mut payload = note("Default");
        payload["picture"] = json!({
            "filename": "pic.png",
            "fields": ["Front"],
            "data": "cGl4ZWxz",
        });
        payload["audio"] = json!([{
            "filename": "voice.mp3",
            "fields": ["Back"],
            "data": "YXVkaW8=",
        }]);
        let response = call_media(&dir, &mut store, json!({"note": payload}));
        assert_eq!(response.error, None, "{response:?}");

        let media = dir.path().join("collection.media");
        assert_eq!(fs::read(media.join("pic.png")).unwrap(), b"pixels");
        assert_eq!(fs::read(media.join("voice.mp3")).unwrap(), b"audio");

        let card = store.find_cards("").expect("find")[0];
        let saved_card = store.card(card).expect("card").expect("exists");
        let saved = store
            .note(saved_card.note_id)
            .expect("note")
            .expect("exists");
        assert_eq!(saved.fields[0], "Question<img src=\"pic.png\">");
        assert_eq!(saved.fields[1], "Answer[sound:voice.mp3]");
    }

    #[test]
    fn add_note_escapes_and_normalizes_media_filenames() {
        let (dir, mut store) = fixture();
        let mut payload = note("Default");
        payload["picture"] = json!({
            "filename": "a&b'.png",
            "fields": ["Front"],
            "data": "cGl4ZWxz",
        });
        let response = call_media(&dir, &mut store, json!({"note": payload}));
        assert_eq!(response.error, None, "{response:?}");
        let media = dir.path().join("collection.media");
        assert_eq!(fs::read(media.join("a&b'.png")).unwrap(), b"pixels");
        let card = store.find_cards("").expect("find")[0];
        let saved_card = store.card(card).expect("card").expect("exists");
        let saved = store
            .note(saved_card.note_id)
            .expect("note")
            .expect("exists");
        assert_eq!(saved.fields[0], "Question<img src=\"a&amp;b&#39;.png\">");

        let mut payload = note("Default");
        payload["fields"]["Front"] = json!("Second");
        payload["picture"] = json!({
            "filename": "e\u{301}.png",
            "fields": ["Front"],
            "data": "cGl4ZWxz",
        });
        let response = call_media(&dir, &mut store, json!({"note": payload}));
        assert_eq!(response.error, None, "{response:?}");
        assert_eq!(fs::read(media.join("é.png")).unwrap(), b"pixels");
        let card = store.find_cards("Second").expect("find")[0];
        let saved_card = store.card(card).expect("card").expect("exists");
        let saved = store
            .note(saved_card.note_id)
            .expect("note")
            .expect("exists");
        assert_eq!(saved.fields[0], "Second<img src=\"é.png\">");
    }

    #[test]
    fn add_note_sanitizes_media_filenames() {
        let (dir, mut store) = fixture();
        let mut payload = note("Default");
        payload["picture"] = json!({
            "filename": "../bad:<name>.png",
            "fields": ["Front"],
            "data": "cGl4ZWxz",
        });
        let response = call_media(&dir, &mut store, json!({"note": payload}));
        assert_eq!(response.error, None, "{response:?}");

        let media = dir.path().join("collection.media");
        assert_eq!(fs::read(media.join("badname.png")).unwrap(), b"pixels");
        assert!(!dir.path().join("badname.png").exists());
    }

    #[test]
    fn rejected_duplicate_leaves_no_media_behind() {
        let (dir, mut store) = fixture();
        add_card(&mut store);
        let media = dir.path().join("collection.media");
        fs::create_dir_all(&media).expect("media dir");
        fs::write(media.join("duplicate.mp3"), b"old").expect("existing media");
        let mut payload = note("Default");
        payload["audio"] = json!({
            "filename": "duplicate.mp3",
            "fields": ["Back"],
            "data": "YXVkaW8=",
        });
        let response = call_media(&dir, &mut store, json!({"note": payload}));
        assert!(response.error.unwrap_or_default().contains("duplicate"));
        assert_eq!(fs::read(media.join("duplicate.mp3")).unwrap(), b"old");
        let staged: Vec<_> = fs::read_dir(&media)
            .expect("media dir")
            .filter_map(Result::ok)
            .filter(|entry| {
                entry.file_name().to_string_lossy().starts_with(".ranki-")
            })
            .collect();
        assert!(staged.is_empty(), "{staged:?}");
    }

    #[test]
    fn stage_media_publishes_from_a_temporary_stage_directory() {
        let directory = tempfile::tempdir().expect("tempdir");
        let media = directory.path().join("collection.media");
        fs::create_dir_all(&media).expect("media dir");
        let attachment = super::MediaAttachment {
            filename: String::from("pic.png"),
            bytes: b"pixels".to_vec(),
            marker: String::from("<img src=\"pic.png\">"),
            field_indices: vec![0],
        };
        let attachments = [attachment];

        let (stage, staged) =
            super::stage_media(&attachments, &media).expect("staged media");
        let name = stage.file_name().unwrap_or_default().to_string_lossy();
        assert!(name.starts_with(".ranki-stage-"), "{name}");
        assert_eq!(fs::read(&staged[0]).expect("staged file"), b"pixels");

        let published =
            super::publish_media(&attachments, &staged, &stage, &media)
                .expect("published media");
        super::finish_media(&published).expect("cleanup");
        assert_eq!(fs::read(media.join("pic.png")).expect("media"), b"pixels");
        assert!(
            !stage.exists(),
            "publishing removes the stage directory: {}",
            stage.display()
        );
    }

    #[test]
    fn repeated_media_filename_keeps_the_last_attachment() {
        let (dir, mut store) = fixture();
        let mut payload = note("Default");
        payload["picture"] = json!([
            {"filename": "same.png", "fields": ["Front"], "data": "Zmlyc3Q="},
            {"filename": "same.png", "fields": ["Front"], "data": "c2Vjb25k"},
        ]);
        let response = call_media(&dir, &mut store, json!({"note": payload}));
        assert_eq!(response.error, None, "{response:?}");
        let media = dir.path().join("collection.media");
        assert_eq!(fs::read(media.join("same.png")).unwrap(), b"second");
        assert_eq!(fs::read_dir(&media).unwrap().count(), 1);
    }

    #[test]
    fn failed_media_rename_removes_staged_files() {
        let (dir, mut store) = fixture();
        let media = dir.path().join("collection.media");
        fs::create_dir_all(media.join("collision.png"))
            .expect("blocking directory");
        let mut payload = note("Default");
        payload["picture"] = json!({
            "filename": "collision.png",
            "fields": ["Front"],
            "data": "cGl4ZWxz",
        });
        let response = call_media(&dir, &mut store, json!({"note": payload}));
        assert!(
            response
                .error
                .unwrap_or_default()
                .contains("cannot write media")
        );
        let staged: Vec<_> = fs::read_dir(&media)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry.file_name().to_string_lossy().starts_with(".ranki-")
            })
            .collect();
        assert!(staged.is_empty(), "{staged:?}");
    }

    #[test]
    fn media_filename_filters_invalid_characters_before_nfc() {
        assert_eq!(
            super::safe_media_filename("e\u{0001}\u{301}.png")
                .ok()
                .as_deref(),
            Some("é.png")
        );
    }

    #[test]
    fn base64_media_rejects_trailing_junk_after_padding() {
        assert_eq!(super::decode_base64("YQ== \n").ok(), Some(b"a".to_vec()));
        for input in ["YQ==junk", "YQ=Zg==", "YQ==="] {
            assert!(super::decode_base64(input).is_err(), "{input}");
        }
    }

    #[test]
    fn base64_media_accepts_unpadded_and_partially_padded_input() {
        assert_eq!(super::decode_base64("YQ").ok(), Some(b"a".to_vec()));
        assert_eq!(super::decode_base64("YQ=").ok(), Some(b"a".to_vec()));
        assert_eq!(super::decode_base64("YWI").ok(), Some(b"ab".to_vec()));
        assert_eq!(
            super::decode_base64("cGl4ZWw").ok(),
            Some(b"pixel".to_vec())
        );
    }

    #[test]
    fn add_note_accepts_unpadded_media_data() {
        let (dir, mut store) = fixture();
        let mut payload = note("Default");
        payload["picture"] = json!({
            "filename": "pic.png",
            "fields": ["Front"],
            "data": "cGl4ZWw",
        });
        let response = call_media(&dir, &mut store, json!({"note": payload}));
        assert_eq!(response.error, None, "{response:?}");
        let media = dir.path().join("collection.media");
        assert_eq!(fs::read(media.join("pic.png")).unwrap(), b"pixel");
    }

    #[test]
    fn media_cleanup_failure_reports_the_created_note_id() {
        let error = super::media_cleanup_error("remove stage failed", Some(42));
        let text = error.to_string();
        assert!(text.contains("42"), "{text}");
        assert!(
            text.contains("note was created but media cleanup failed"),
            "{text}"
        );
    }
}
