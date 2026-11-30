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
use std::path::Path;
use std::path::PathBuf;
use std::process;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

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
    let rect = |mask: &MaskRect, shape: MaskShape| OcclusionMask {
        shape,
        rect: NormalizedRect {
            left: mask.left,
            top: mask.top,
            width: mask.width,
            height: mask.height,
        },
    };
    rects
        .iter()
        .map(|mask| rect(mask, MaskShape::Rect))
        .chain(ellipses.iter().map(|mask| rect(mask, MaskShape::Ellipse)))
        .collect()
}

fn occlusion_text(
    occlusions: &[String],
    masks: &[OcclusionMask],
) -> CliResult<String> {
    let built = occlusion_field(masks);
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

fn stage_image_temp(media_dir: &Path, image: &Path) -> CliResult<PathBuf> {
    let mut source = fs::File::open(image)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| CliError::Message(error.to_string()))?
        .as_nanos();
    for attempt in 0..100_u32 {
        let candidate = media_dir.join(format!(
            ".ranki-media-{}-{stamp}-{attempt}.tmp",
            process::id()
        ));
        let mut staged = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        if let Err(error) = io::copy(&mut source, &mut staged) {
            let _ = fs::remove_file(&candidate);
            return Err(error.into());
        }
        return Ok(candidate);
    }
    Err(CliError::Message(
        "cannot allocate a temporary media file".into(),
    ))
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
        Ok(path) => path,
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
        fs::copy(&staged, &reserved)?;
        let ids = collection.add_note(&note)?;
        let _ = fs::remove_file(&staged);
        Ok(ids)
    })();
    let ids = match result {
        Ok(ids) => ids,
        Err(error) => {
            let _ = fs::remove_file(&staged);
            let _ = fs::remove_file(&reserved);
            return Err(error);
        }
    };
    for id in ids {
        write_line(format_args!("{id}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use ranki_model::occlusion::occlusion_field;
    use ranki_model::parse_image_occlusion_field;
    use std::path::Path;

    use super::parse_rect;
    use super::shapes;
    use crate::cli::Cli;
    use crate::cli::Command;

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from(args).unwrap_or_else(|error| panic!("{error}"))
    }

    #[test]
    fn add_image_occlusion_collects_markers_and_fields() {
        let cli = parse(&[
            "ranki",
            "add-image-occlusion",
            "--deck",
            "1",
            "--image",
            "/tmp/diagram.png",
            "--occlusion",
            "{{c1::image-occlusion:rect:left=.1:top=.2:width=.3:height=.4}}",
            "--occlusion",
            "{{c2::image-occlusion:ellipse:left=.5:top=.6:width=.2:height=.2}}",
            "--header",
            "Diagram",
            "--back-extra",
            "More",
            "--tag",
            "io",
        ]);
        let Some(Command::AddImageOcclusion {
            image,
            occlusions,
            header,
            back_extra,
            tags,
            ..
        }) = cli.command
        else {
            panic!("wrong command");
        };
        assert_eq!(image, Path::new("/tmp/diagram.png"));
        assert_eq!(occlusions.len(), 2);
        assert!(occlusions[1].contains("c2"));
        assert_eq!(header.as_deref(), Some("Diagram"));
        assert_eq!(back_extra.as_deref(), Some("More"));
        assert_eq!(tags, ["io"]);
    }

    #[test]
    fn add_image_occlusion_accepts_rects_and_ellipses() {
        let cli = parse(&[
            "ranki",
            "add-image-occlusion",
            "--deck",
            "1",
            "--image",
            "/tmp/diagram.png",
            "--rect",
            "0.1,0.2,0.3,0.4",
            "--ellipse",
            "0.5,0.5,0.2,0.2",
            "--rect",
            "0,0,1,1",
        ]);
        let Some(Command::AddImageOcclusion {
            rects,
            ellipses,
            occlusions,
            ..
        }) = cli.command
        else {
            panic!("wrong command");
        };
        assert_eq!(occlusions.len(), 0);
        assert_eq!(rects.len(), 2);
        assert_eq!(ellipses.len(), 1);
        let masks = shapes(&rects, &ellipses);
        assert_eq!(
            occlusion_field(&masks),
            "{{c1::image-occlusion:rect:left=0.1:top=0.2:width=0.3:height=0.4}}<br>\
             {{c2::image-occlusion:rect:left=0:top=0:width=1:height=1}}<br>\
             {{c3::image-occlusion:ellipse:left=0.5:top=0.5:width=0.2:height=0.2}}"
        );
        let parsed = parse_image_occlusion_field(&occlusion_field(&masks));
        assert_eq!(parsed.shapes.len(), 3);
        assert_eq!(parsed.shapes[2].ordinals, [3]);
    }

    #[test]
    fn add_image_occlusion_rejects_out_of_range_rects() {
        assert!(parse_rect("0.1,0.2,0.3").is_err());
        assert!(parse_rect("0.1,0.2,0.3,1.4").is_err());
        assert!(parse_rect("0.1,0.2,0,0.3").is_err());
        assert!(parse_rect("left,top,width,height").is_err());
        assert_eq!(
            parse_rect(" 0.25 , 0.5, 0.125, 0.25 ").map(|mask| (
                mask.left,
                mask.top,
                mask.width,
                mask.height
            )),
            Ok((0.25, 0.5, 0.125, 0.25))
        );
    }

    #[test]
    fn add_image_occlusion_needs_markers_or_shapes() {
        assert_eq!(shapes(&[], &[]).len(), 0);
        assert_eq!(occlusion_field(&[]), "");
        assert!(
            Cli::try_parse_from([
                "ranki",
                "add-image-occlusion",
                "--deck",
                "1",
                "--image",
                "/tmp/diagram.png",
            ])
            .is_err()
        );
    }
}
