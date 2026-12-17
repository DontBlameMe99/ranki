use ranki_model::Id;
use ranki_model::NewNote;
use ranki_model::Store;
use ranki_model::image_occlusion::ShapeKind;
use ranki_model::occlusion::NormalizedRect;
use ranki_model::occlusion::OcclusionMask;
use ranki_model::occlusion::occlusion_field;
use ranki_model::parse_image_occlusion_field;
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
use crate::commands::StoreContext;
use crate::output::write_line;
use crate::store::find_model_by_id;
use crate::store::resolve_model_name;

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

pub fn shapes(rects: &[MaskRect], ellipses: &[MaskRect]) -> Vec<OcclusionMask> {
    let build = |rect: &MaskRect, shape: ShapeKind| OcclusionMask {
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
        .map(|entry| build(entry, ShapeKind::Rect))
        .chain(
            ellipses
                .iter()
                .map(|entry| build(entry, ShapeKind::Ellipse)),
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

fn image_occlusion_model(
    collection: &mut ranki_storage::Collection,
) -> CliResult<Id> {
    let model_id = resolve_model_name(collection, "Image Occlusion", true)?;
    let models = collection.models()?;
    let model = find_model_by_id(&models, model_id).ok_or_else(|| {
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

#[derive(Debug, clap::Args)]
pub struct AddImageOcclusionArgs {
    #[arg(long = "deck", value_name = "ID_OR_NAME")]
    pub deck: DeckRef,
    /// Image file to read.
    #[arg(long, value_name = "PATH")]
    pub image: PathBuf,
    #[arg(
        long = "occlusion",
        value_name = "MARKER",
        required_unless_present_any = ["rects", "ellipses"],
        conflicts_with_all = ["rects", "ellipses"]
    )]
    pub occlusions: Vec<String>,
    #[arg(
        long = "rect",
        value_name = "LEFT,TOP,WIDTH,HEIGHT",
        value_parser = parse_rect
    )]
    pub rects: Vec<MaskRect>,
    #[arg(
        long = "ellipse",
        value_name = "LEFT,TOP,WIDTH,HEIGHT",
        value_parser = parse_rect
    )]
    pub ellipses: Vec<MaskRect>,
    #[arg(long, value_name = "TEXT")]
    pub header: Option<String>,
    #[arg(long = "back-extra", value_name = "TEXT")]
    pub back_extra: Option<String>,
    #[arg(long, value_name = "TEXT")]
    pub comments: Option<String>,
    /// Tag to add; repeat once per tag.
    #[arg(long = "tag", value_name = "TAG")]
    pub tags: Vec<String>,
}

impl AddImageOcclusionArgs {
    fn store_image(
        self,
        ctx: &mut StoreContext<'_>,
        occlusion: String,
    ) -> CliResult<Vec<Id>> {
        let deck_id = ctx.resolve_deck(&self.deck)?;
        let model_id = image_occlusion_model(ctx.collection)?;
        let media_name = safe_media_name(&self.image)?;
        fs::create_dir_all(ctx.media_dir)?;
        let reserved = reserve_media_name(ctx.media_dir, media_name)?;
        let staged = match stage_image_temp(ctx.media_dir, &self.image) {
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
                self.header.unwrap_or_default(),
                self.back_extra.unwrap_or_default(),
                self.comments.unwrap_or_default(),
            ];
            let stored_fields = ctx.convert_math_fields(&fields, &[])?;
            let note = NewNote {
                model_id,
                deck_id,
                fields: stored_fields,
                tags: self.tags,
            };
            fs::copy(staged.path(), &reserved)?;
            Ok(ctx.collection.add_note(&note)?)
        })();
        drop(staged);
        match result {
            Ok(ids) => Ok(ids),
            Err(error) => {
                let _ = fs::remove_file(&reserved);
                Err(error)
            }
        }
    }

    pub fn run(self, ctx: &mut StoreContext<'_>) -> CliResult<()> {
        let occlusion = occlusion_text(
            &self.occlusions,
            &shapes(&self.rects, &self.ellipses),
        )?;
        for id in self.store_image(ctx, occlusion)? {
            write_line(format_args!("{id}"))?;
        }
        Ok(())
    }
}
