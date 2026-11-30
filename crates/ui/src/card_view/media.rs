//! Card media: the images and sounds a field names, and how they draw.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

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

/// How much of the file the size lives in. JPEG puts it after the tables.
const HEADER_BYTES: u64 = 64 * 1024;

/// The pixel size of an image file, read from its header.
///
/// Image occlusion places masks by fractions of the picture, and the decoder
/// reports its size off-thread, so the first frames have no size to ask for.
/// A header is a few dozen bytes, read once per file.
#[must_use]
pub fn picture_size(path: &Path) -> Option<(u32, u32)> {
    static SIZES: OnceLock<Mutex<HashMap<PathBuf, (u32, u32)>>> =
        OnceLock::new();
    let sizes = SIZES.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(size) =
        sizes.lock().ok().and_then(|sizes| sizes.get(path).copied())
    {
        return Some(size);
    }
    let size = read_picture_size(path)?;
    if let Ok(mut sizes) = sizes.lock() {
        let _ = sizes.insert(path.to_path_buf(), size);
    }
    Some(size)
}

fn read_picture_size(path: &Path) -> Option<(u32, u32)> {
    let mut head = Vec::new();
    File::open(path)
        .ok()?
        .take(HEADER_BYTES)
        .read_to_end(&mut head)
        .ok()?;
    png_size(&head)
        .or_else(|| gif_size(&head))
        .or_else(|| jpeg_size(&head))
        .or_else(|| webp_size(&head))
}

fn png_size(head: &[u8]) -> Option<(u32, u32)> {
    let signature = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    if head.get(..8)? != signature || head.get(12..16)? != b"IHDR" {
        return None;
    }
    Some((be32(head.get(16..20)?)?, be32(head.get(20..24)?)?))
}

fn gif_size(head: &[u8]) -> Option<(u32, u32)> {
    if head.get(..6)? != b"GIF87a" && head.get(..6)? != b"GIF89a" {
        return None;
    }
    Some((
        u32::from(le16(head.get(6..8)?)?),
        u32::from(le16(head.get(8..10)?)?),
    ))
}

fn jpeg_size(head: &[u8]) -> Option<(u32, u32)> {
    if head.get(..2)? != [0xff, 0xd8] {
        return None;
    }
    let mut at = 2;
    loop {
        if head.get(at) != Some(&0xff) {
            return None;
        }
        let marker = head.get(at.checked_add(1)?).copied()?;
        // Standalone markers carry no length.
        if (0xd0..=0xd9).contains(&marker) {
            at = at.checked_add(2)?;
            continue;
        }
        let length_at = at.checked_add(2)?;
        let length =
            usize::from(be16(head.get(length_at..length_at.checked_add(2)?)?)?);
        // Every start-of-frame marker holds the size after its precision.
        let frame = matches!(
            marker,
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf
        );
        if frame {
            let height_at = length_at.checked_add(3)?;
            let width_at = height_at.checked_add(2)?;
            let height = u32::from(be16(head.get(height_at..width_at)?)?);
            let width =
                u32::from(be16(head.get(width_at..width_at.checked_add(2)?)?)?);
            return Some((width, height));
        }
        if length < 2 {
            return None;
        }
        at = at.checked_add(2)?.checked_add(length)?;
    }
}

fn webp_size(head: &[u8]) -> Option<(u32, u32)> {
    if head.get(..4)? != b"RIFF" || head.get(8..12)? != b"WEBP" {
        return None;
    }
    match head.get(12..16)? {
        b"VP8 " => {
            if head.get(23..26)? != [0x9d, 0x01, 0x2a] {
                return None;
            }
            let width = le16(head.get(26..28)?)? & 0x3fff;
            let height = le16(head.get(28..30)?)? & 0x3fff;
            Some((u32::from(width), u32::from(height)))
        }
        b"VP8L" => {
            if head.get(20) != Some(&0x2f) {
                return None;
            }
            let bits = le32(head.get(21..25)?)?;
            let width = (bits & 0x3fff).checked_add(1)?;
            let height = ((bits >> 14) & 0x3fff).checked_add(1)?;
            Some((width, height))
        }
        b"VP8X" => {
            let width = le24(head.get(24..27)?)?.checked_add(1)?;
            let height = le24(head.get(27..30)?)?.checked_add(1)?;
            Some((width, height))
        }
        _ => None,
    }
}

fn be16(bytes: &[u8]) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.try_into().ok()?))
}

fn be32(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.try_into().ok()?))
}

fn le16(bytes: &[u8]) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

fn le24(bytes: &[u8]) -> Option<u32> {
    let [low, middle, high] = <[u8; 3]>::try_from(bytes).ok()?;
    Some(u32::from(low) | (u32::from(middle) << 8) | (u32::from(high) << 16))
}

fn le32(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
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

#[cfg(test)]
mod tests {
    use super::picture_size;
    use std::io::Write;

    fn sized(name: &str, head: &[u8]) -> Option<(u32, u32)> {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(name);
        let mut file = std::fs::File::create(&path).expect("write fixture");
        file.write_all(head).expect("write fixture");
        picture_size(&path)
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut head = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        head.extend_from_slice(&13u32.to_be_bytes());
        head.extend_from_slice(b"IHDR");
        head.extend_from_slice(&width.to_be_bytes());
        head.extend_from_slice(&height.to_be_bytes());
        head.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
        head
    }

    #[test]
    fn reads_the_size_from_a_png() {
        assert_eq!(sized("card.png", &png(720, 340)), Some((720, 340)));
    }

    #[test]
    fn reads_the_size_from_a_gif() {
        let mut head = b"GIF89a".to_vec();
        head.extend_from_slice(&320u16.to_le_bytes());
        head.extend_from_slice(&240u16.to_le_bytes());
        assert_eq!(sized("card.gif", &head), Some((320, 240)));
    }

    #[test]
    fn reads_the_size_past_the_jpeg_tables() {
        let mut head = vec![0xff, 0xd8];
        // An APP0 segment the size sits behind, as a real photo has.
        head.extend_from_slice(&[0xff, 0xe0, 0x00, 0x10]);
        head.extend_from_slice(&[0u8; 14]);
        head.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 0x08]);
        head.extend_from_slice(&300u16.to_be_bytes());
        head.extend_from_slice(&500u16.to_be_bytes());
        head.extend_from_slice(&[0u8; 8]);
        assert_eq!(sized("card.jpg", &head), Some((500, 300)));
    }

    #[test]
    fn reads_the_size_from_a_lossless_webp() {
        let mut head = b"RIFF".to_vec();
        head.extend_from_slice(&[0u8; 4]);
        head.extend_from_slice(b"WEBP");
        head.extend_from_slice(b"VP8L");
        head.extend_from_slice(&[0u8; 4]);
        head.push(0x2f);
        let bits = 0x012b_u32 | (0x00c7_u32 << 14);
        head.extend_from_slice(&bits.to_le_bytes());
        assert_eq!(sized("card.webp", &head), Some((300, 200)));
    }

    #[test]
    fn a_file_that_is_not_an_image_has_no_size() {
        assert_eq!(sized("card.png", b"not an image"), None);
    }
}
