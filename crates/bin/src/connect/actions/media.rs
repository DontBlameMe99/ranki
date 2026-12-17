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
use ranki_sync::safe_media_name;
use serde_json::Value;
use serde_json::json;
use unicode_normalization::UnicodeNormalization;

use crate::connect::params::member;
use crate::connect::params::param_str;
use crate::connect::rpc::RpcError;

pub struct MediaAttachment {
    filename: String,
    bytes: Vec<u8>,
    marker: String,
    field_indices: Vec<usize>,
}

impl MediaAttachment {
    fn field_indices(&self) -> &[usize] {
        &self.field_indices
    }

    fn marker(&self) -> &str {
        &self.marker
    }
}

#[derive(Clone, Copy)]
enum MediaKind {
    Sound,
    Picture,
}

impl MediaKind {
    fn marker(self, filename: &str) -> String {
        match self {
            Self::Sound => format!("[sound:{filename}]"),
            Self::Picture => {
                format!("<img src=\"{}\">", escape_html_attribute(filename))
            }
        }
    }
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

pub fn prepare_media(
    note: &Value,
    field_names: &[String],
) -> Result<Vec<MediaAttachment>, RpcError> {
    let mut attachments = Vec::new();
    for (key, kind) in [
        ("audio", MediaKind::Sound),
        ("video", MediaKind::Sound),
        ("picture", MediaKind::Picture),
    ] {
        let Some(value) = note.get(key) else {
            continue;
        };
        attachments.extend(attachments_for(value, kind, field_names)?);
    }
    Ok(attachments)
}

fn attachments_for(
    value: &Value,
    kind: MediaKind,
    field_names: &[String],
) -> Result<Vec<MediaAttachment>, RpcError> {
    let entries: Vec<&Value> = value
        .as_array()
        .map_or_else(|| vec![value], |array| array.iter().collect());
    let mut attachments = Vec::new();
    for entry in entries {
        if let Some(attachment) = parse_attachment(entry, kind, field_names)? {
            attachments.push(attachment);
        }
    }
    Ok(attachments)
}

fn parse_attachment(
    entry: &Value,
    kind: MediaKind,
    field_names: &[String],
) -> Result<Option<MediaAttachment>, RpcError> {
    let filename = param_str(entry, "filename")?;
    let targets = entry
        .get("fields")
        .and_then(Value::as_array)
        .ok_or("invalid parameter: media fields")?;
    if targets.is_empty() {
        return Ok(None);
    }
    let bytes = media_bytes(entry)?;
    let safe_filename = safe_media_filename(filename)?;
    let marker = kind.marker(&safe_filename);
    let field_indices = field_indices(targets, field_names)?;
    Ok(Some(MediaAttachment {
        filename: safe_filename,
        bytes,
        marker,
        field_indices,
    }))
}

fn media_bytes(entry: &Value) -> Result<Vec<u8>, RpcError> {
    if let Some(data) = entry.get("data").and_then(Value::as_str) {
        return decode_base64(data);
    }
    if let Some(path) = entry.get("path").and_then(Value::as_str) {
        return fs::read(path)
            .map_err(|error| format!("cannot read media: {error}").into());
    }
    Err("media requires a \"data\" or \"path\" field".into())
}

pub fn apply_media(attachments: &[MediaAttachment], fields: &mut [String]) {
    for attachment in attachments {
        append_attachment(attachment, fields);
    }
}

fn append_attachment(attachment: &MediaAttachment, fields: &mut [String]) {
    for index in attachment.field_indices() {
        if let Some(value) = fields.get_mut(*index) {
            value.push_str(attachment.marker());
        }
    }
}

fn create_stage_dir(media_dir: &Path) -> Result<PathBuf, RpcError> {
    tempfile::Builder::new()
        .prefix(".ranki-stage-")
        .tempdir_in(media_dir)
        .map(tempfile::TempDir::keep)
        .map_err(|error| {
            format!("cannot create media staging directory: {error}").into()
        })
}

pub struct StagedMedia {
    directory: PathBuf,
    files: Vec<PathBuf>,
}

impl StagedMedia {
    pub fn cleanup(&self) {
        cleanup_stage(&self.directory);
    }
}

pub fn stage_media(
    attachments: &[MediaAttachment],
    media_dir: &Path,
) -> Result<StagedMedia, RpcError> {
    if attachments.is_empty() {
        return Ok(StagedMedia {
            directory: PathBuf::new(),
            files: Vec::new(),
        });
    }
    fs::create_dir_all(media_dir)
        .map_err(|error| format!("cannot create media directory: {error}"))?;
    let directory = create_stage_dir(media_dir)?;
    let mut files = Vec::new();
    for (index, attachment) in attachments.iter().enumerate() {
        let path = directory.join(index.to_string());
        if let Err(error) = fs::write(&path, &attachment.bytes) {
            cleanup_stage(&directory);
            return Err(format!("cannot stage media: {error}").into());
        }
        files.push(path);
    }
    Ok(StagedMedia { directory, files })
}

pub struct PublishedMedia {
    stage: PathBuf,
    media_dir: PathBuf,
    backups: Vec<(PathBuf, Option<PathBuf>)>,
}

impl PublishedMedia {
    fn new(stage: &Path, media_dir: &Path) -> Self {
        Self {
            stage: stage.to_path_buf(),
            media_dir: media_dir.to_path_buf(),
            backups: Vec::new(),
        }
    }

    fn install(
        &mut self,
        attachment: &MediaAttachment,
        staged: &Path,
    ) -> Result<(), RpcError> {
        let target = self.media_dir.join(&attachment.filename);
        if target.is_dir() {
            let detail = self.rollback().err().unwrap_or_default();
            return Err(format!(
                "cannot write media: target is a directory; {detail}"
            )
            .into());
        }
        let backup = self.backup_existing(&target)?;
        if let Err(error) = fs::rename(staged, &target) {
            restore_media_backup(backup.as_deref(), &target);
            let detail = self.rollback().err().unwrap_or_default();
            return Err(format!("cannot write media: {error}; {detail}").into());
        }
        self.backups.push((target, backup));
        Ok(())
    }

    fn backup_existing(
        &self,
        target: &Path,
    ) -> Result<Option<PathBuf>, RpcError> {
        if !target.exists() {
            return Ok(None);
        }
        let backup_path =
            self.stage.join(format!("backup-{}", self.backups.len()));
        if let Err(error) = fs::rename(target, &backup_path) {
            let detail = self.rollback().err().unwrap_or_default();
            return Err(
                format!("cannot back up media: {error}; {detail}").into()
            );
        }
        Ok(Some(backup_path))
    }

    pub fn rollback(&self) -> Result<(), String> {
        rollback_backups(&self.backups, &self.stage)
    }

    pub fn finish(&self) -> Result<(), RpcError> {
        cleanup_stage_result(&self.stage).map_err(RpcError::from)
    }
}

fn restore_media_backup(backup: Option<&Path>, target: &Path) {
    if let Some(backup_path) = backup {
        let _ = fs::rename(backup_path, target);
    }
}

fn rollback_backups(
    backups: &[(PathBuf, Option<PathBuf>)],
    stage: &Path,
) -> Result<(), String> {
    let mut errors = Vec::new();
    for (target, backup) in backups.iter().rev() {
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
    if let Err(error) = cleanup_stage_result(stage) {
        errors.push(error);
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

pub fn publish_media(
    attachments: &[MediaAttachment],
    staged: &StagedMedia,
    media_dir: &Path,
) -> Result<PublishedMedia, RpcError> {
    let mut published = PublishedMedia::new(&staged.directory, media_dir);
    for (attachment, path) in attachments.iter().zip(&staged.files) {
        published.install(attachment, path)?;
    }
    Ok(published)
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

fn standalone_media_name(filename: &str) -> Result<String, RpcError> {
    safe_media_name(filename).map_or_else(
        || Err(format!("invalid media filename: {filename}").into()),
        |name| Ok(name.to_owned()),
    )
}

pub fn store_media_file(
    media_dir: &Path,
    params: &Value,
) -> Result<Value, RpcError> {
    let filename = param_str(params, "filename")?;
    let data = member(params, "data")?
        .as_str()
        .ok_or("invalid parameter: data")?;
    let safe_name = standalone_media_name(filename)?;
    let bytes = decode_base64(data)?;
    let attachment = MediaAttachment {
        filename: safe_name,
        bytes,
        marker: String::new(),
        field_indices: Vec::new(),
    };
    let attachments = vec![attachment];
    let staged = stage_media(&attachments, media_dir)?;
    let published = match publish_media(&attachments, &staged, media_dir) {
        Ok(published) => published,
        Err(error) => {
            staged.cleanup();
            return Err(error);
        }
    };
    published.finish()?;
    Ok(json!(true))
}

pub fn retrieve_media_file(
    media_dir: &Path,
    params: &Value,
) -> Result<Value, RpcError> {
    let filename = param_str(params, "filename")?;
    let safe_name = standalone_media_name(filename)?;
    let path = media_dir.join(&safe_name);
    if !path.is_file() {
        return Err(format!("media file not found: {safe_name}").into());
    }
    let bytes = fs::read(&path)
        .map_err(|error| format!("cannot read media file: {error}"))?;
    Ok(json!(BASE64.encode(bytes)))
}

pub fn get_media_files_directory(media_dir: &Path) -> Value {
    let path =
        fs::canonicalize(media_dir).unwrap_or_else(|_| media_dir.to_path_buf());
    json!(path.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use ranki_model::Store;
    use serde_json::json;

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
}
