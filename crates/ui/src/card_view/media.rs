//! Card media: the images and sounds a field names, and how they draw.

use std::path::{Component, Path, PathBuf};

use rune::{El, SurfaceFit, TextStyle, col, el, row, text};

use crate::app::State as AppState;
use crate::card_view::markup::inline::decode_entities;
use crate::theme::{Palette, SPACE_GROUP};

/// A media reference extracted from a field value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaRef {
    pub kind: MediaKind,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Sound,
}

/// Resolves a media name inside the collection media directory.
///
/// Names come from imported card content, so absolute paths and parent
/// segments are rejected instead of escaping `media_dir`.
#[must_use]
pub fn media_path(media_dir: &Path, name: &str) -> Option<PathBuf> {
    let path = Path::new(name);
    let mut components = path.components();
    let single = matches!(components.next(), Some(Component::Normal(_)))
        && components.next().is_none();
    single.then(|| media_dir.join(path))
}

fn media_image(
    images: Option<&rune::ImageCache>,
    media_dir: &Path,
    name: &str,
    height: f32,
    max_width: f32,
    colors: Palette,
) -> El {
    let Some(path) = media_path(media_dir, name) else {
        return unavailable_media(colors, height);
    };
    let Some(images) = images else {
        return unavailable_media(colors, height);
    };
    // Pending images paint nothing and the decode wake repaints them, so the
    // pixels handle is attached before it resolves.
    let pixels = images.file(path, height, 1.0).pixels().clone();
    el().w(max_width.clamp(0.0, 520.0))
        .h(height)
        .pixels_fit(&pixels, SurfaceFit::Fit)
}

fn unavailable_media(colors: Palette, height: f32) -> El {
    text("Media unavailable")
        .font(TextStyle::new(12.0, 400.0))
        .color(colors.subtext)
        .h(height)
        .center()
}

/// Renders field value media into a column of images and sound captions.
#[must_use]
pub fn media_column(
    state: &AppState,
    refs: &[MediaRef],
    colors: Palette,
    height: f32,
    max_width: f32,
) -> El {
    let mut column = col().items_center().gap(SPACE_GROUP);
    for media in refs {
        column = column.child(match media.kind {
            MediaKind::Image => media_image(
                state.images.as_ref(),
                &state.options.paths.media_dir,
                &media.name,
                height,
                max_width,
                colors,
            ),
            MediaKind::Sound => row()
                .items_center()
                .gap(SPACE_GROUP)
                .child(
                    text("[sound]")
                        .font(TextStyle::new(12.0, 400.0))
                        .color(colors.subtext),
                )
                .child(
                    text(media.name.clone())
                        .font(TextStyle::new(12.0, 400.0))
                        .color(colors.mauve),
                ),
        });
    }
    column
}

/// Extracts `<img src>` and `[sound:...]` references without changing fields.
#[must_use]
pub fn media_refs(input: &str) -> Vec<MediaRef> {
    let mut refs = Vec::new();
    let mut cursor = 0usize;
    while let Some(rest) = input.get(cursor..) {
        let image = rest.find("<img ").map(|at| (at, MediaKind::Image));
        let sound = rest.find("[sound:").map(|at| (at, MediaKind::Sound));
        let chosen = match (image, sound) {
            (Some(left), Some(right)) => {
                Some(if left.0 <= right.0 { left } else { right })
            }
            (Some(image), None) => Some(image),
            (None, Some(sound)) => Some(sound),
            (None, None) => None,
        };
        let Some((at, kind)) = chosen else {
            break;
        };
        cursor = cursor.saturating_add(at);
        let rest = input.get(cursor..).unwrap_or("");
        match kind {
            MediaKind::Image => {
                let tag_end = rest
                    .find('>')
                    .map_or(rest.len(), |end| end.saturating_add(1));
                let tag = rest.get(..tag_end).unwrap_or(rest);
                if let Some(after) = tag.find("src=") {
                    let tail = tag.get(after.saturating_add(4)..).unwrap_or("");
                    let quote = tail.chars().next();
                    let name = if quote == Some('"') || quote == Some('\'') {
                        let mark = quote.unwrap_or('"');
                        tail.get(1..)
                            .and_then(|value| {
                                value.find(mark).map(|end| value.get(..end))
                            })
                            .flatten()
                    } else {
                        tail.split(|c: char| c.is_whitespace() || c == '>')
                            .next()
                    };
                    if let Some(name) = name {
                        refs.push(MediaRef {
                            kind,
                            name: decode_entities(name),
                        });
                    }
                }
                cursor = cursor.saturating_add(tag_end);
            }
            MediaKind::Sound => {
                let tail = rest.get(7..).unwrap_or("");
                if let Some(end) = tail.find(']') {
                    let name = tail.get(..end).unwrap_or("");
                    refs.push(MediaRef {
                        kind,
                        name: name.to_owned(),
                    });
                    cursor = cursor
                        .saturating_add(7)
                        .saturating_add(end)
                        .saturating_add(1);
                } else {
                    break;
                }
            }
        }
    }
    refs
}
