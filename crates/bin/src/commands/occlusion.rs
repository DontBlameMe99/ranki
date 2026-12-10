//! Image occlusion note creation and the mask geometry behind it.

use ranki_model::Id;
use ranki_model::MathSyntax;
use ranki_model::NewNote;
use ranki_model::Store;
use ranki_model::occlusion::MaskShape;
use ranki_model::occlusion::NormalizedRect;
use ranki_model::occlusion::OcclusionMask;
use ranki_model::occlusion::occlusion_field;
use ranki_model::parse_image_occlusion_field;
use ranki_storage::Collection;
use std::ffi::OsStr;
use std::fs;
use std::io;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::path::PathBuf;

use crate::CliError;
use crate::CliResult;
use crate::cli::DeckRef;
use crate::cli::ModelRef;
use crate::commands::decks::resolve_deck;
use crate::commands::models::resolve_model;
use crate::commands::notes::convert_math_fields;
use crate::output::write_line;

/// `--rect`/`--ellipse` coordinates: normalized, comma separated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaskRect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

pub fn parse_rect(value: &str) -> Result<MaskRect, String> {
    let parts = value
        .split(',')
        .map(|part| part.trim().parse::<f32>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| {
            format!("expected LEFT,TOP,WIDTH,HEIGHT in 0..1, got {value}")
        })?;
    let [left, top, width, height] = parts.as_slice() else {
        return Err(format!(
            "expected LEFT,TOP,WIDTH,HEIGHT in 0..1, got {value}"
        ));
    };
    let inside = |number: &f32| (0.0..=1.0).contains(number);
    if !inside(left)
        || !inside(top)
        || !inside(width)
        || !inside(height)
        || *width <= 0.0
        || *height <= 0.0
    {
        return Err(format!("mask coordinates must stay in 0..1: {value}"));
    }
    Ok(MaskRect {
        left: *left,
        top: *top,
        width: *width,
        height: *height,
    })
}

/// Rectangles first, then ellipses, in the order the flags were given.
pub fn shapes(rects: &[MaskRect], ellipses: &[MaskRect]) -> Vec<OcclusionMask> {
    let build = |rect: &MaskRect, shape: MaskShape| OcclusionMask {
        shape,
        rect: NormalizedRect {
            left: rect.left,
            top: rect.top,
            width: rect.width,
            height: rect.height,
        },
        ..OcclusionMask::default()
    };
    rects
        .iter()
        .map(|entry| build(entry, MaskShape::Rect))
        .chain(
            ellipses
                .iter()
                .map(|entry| build(entry, MaskShape::Ellipse)),
        )
        .enumerate()
        .map(|(index, mut mask)| {
            mask.ordinal =
                u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1);
            mask
        })
        .collect()
}

fn occlusion_text(
    occlusions: &[String],
    masks: &[OcclusionMask],
) -> CliResult<String> {
    let built = occlusion_field(masks, false);
    let raw = occlusions.join("<br>");
    let occlusion = [built, raw]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("<br>");
    let parsed = parse_image_occlusion_field(&occlusion);
    if parsed.shapes.is_empty() {
        return Err(CliError::Message(
            "no image-occlusion markers found".to_owned(),
        ));
    }
    Ok(occlusion)
}

fn image_occlusion_model(collection: &mut Collection) -> CliResult<Id> {
    let model_id = resolve_model(
        collection,
        &ModelRef::Name("Image Occlusion".to_owned()),
    )?;
    let model = collection
        .models()?
        .into_iter()
        .find(|entry| entry.id == model_id)
        .ok_or_else(|| {
            CliError::Message("image occlusion model missing".into())
        })?;
    if model.fields.len() != 5 {
        return Err(CliError::Message(format!(
            "image occlusion model needs 5 fields, found {}",
            model.fields.len()
        )));
    }
    Ok(model_id)
}

fn safe_media_name(image: &Path) -> CliResult<&str> {
    let name = image
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| CliError::Message("invalid image file name".into()))?;
    if name.is_empty() || name.contains(['"', '<', '>']) {
        return Err(CliError::Message("unsafe image file name".into()));
    }
    Ok(name)
}

fn stage_image_temp(
    media_dir: &Path,
    image: &Path,
) -> CliResult<tempfile::NamedTempFile> {
    let mut source = fs::File::open(image)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(".ranki-media-").suffix(".tmp");
    // The copy that publishes the image gives it the staged file's mode, so
    // the staged file is created with the mode a plain create would have, less
    // the umask.
    #[cfg(unix)]
    builder.permissions(fs::Permissions::from_mode(0o666));
    let mut staged = builder.tempfile_in(media_dir)?;
    io::copy(&mut source, staged.as_file_mut())?;
    Ok(staged)
}

fn reserve_media_name(
    media_dir: &Path,
    media_name: &str,
) -> CliResult<PathBuf> {
    let destination = media_dir.join(media_name);
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination)
    {
        Ok(_) => Ok(destination),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            Err(CliError::Message(format!(
                "media file already exists: {media_name}"
            )))
        }
        Err(error) => Err(error.into()),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the image occlusion command maps one flag per note field"
)]
pub fn add_image_occlusion(
    collection: &mut Collection,
    media_dir: &Path,
    deck: &DeckRef,
    image: &Path,
    occlusions: &[String],
    rects: &[MaskRect],
    ellipses: &[MaskRect],
    header: Option<&str>,
    back_extra: Option<&str>,
    comments: Option<&str>,
    tags: &[String],
    math_syntax: MathSyntax,
    json: bool,
) -> CliResult<()> {
    let occlusion = occlusion_text(occlusions, &shapes(rects, ellipses))?;
    let deck_id = resolve_deck(collection, deck)?;
    let model_id = image_occlusion_model(collection)?;
    let media_name = safe_media_name(image)?;
    fs::create_dir_all(media_dir)?;
    let reserved = reserve_media_name(media_dir, media_name)?;
    let staged = match stage_image_temp(media_dir, image) {
        Ok(staged) => staged,
        Err(error) => {
            let _ = fs::remove_file(&reserved);
            return Err(error);
        }
    };
    let result = (|| {
        let fields = vec![
            occlusion,
            format!("<img src=\"{media_name}\">"),
            header.unwrap_or_default().to_owned(),
            back_extra.unwrap_or_default().to_owned(),
            comments.unwrap_or_default().to_owned(),
        ];
        let stored_fields =
            convert_math_fields(math_syntax, &fields, &[], json)?;
        let note = NewNote {
            model_id,
            deck_id,
            fields: stored_fields,
            tags: tags.to_vec(),
        };
        fs::copy(staged.path(), &reserved)?;
        let ids = collection.add_note(&note)?;
        Ok(ids)
    })();
    // The staged copy is deleted here whether or not the note was added.
    drop(staged);
    let ids = match result {
        Ok(ids) => ids,
        Err(error) => {
            let _ = fs::remove_file(&reserved);
            return Err(error);
        }
    };
    for id in ids {
        write_line(format_args!("{id}"))?;
    }
    Ok(())
}
