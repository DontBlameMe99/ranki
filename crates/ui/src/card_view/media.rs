//! Card media: the images and sounds a field names, and how they draw.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use rune::{Cursor, El, SurfaceFit, TextStyle, Tx, col, el, row, text};

use crate::app::State as AppState;
use crate::card_view::markup::inline::{
    decode_entities, hides_element, is_void_element, tag_name,
};
use crate::components;
use crate::icons;
use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{Bordered, Palette, Rounding};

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
    Video,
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

/// The pixel size of an image file, read from its header.
///
/// Image occlusion places masks by fractions of the picture, and the decoder
/// reports its size off-thread, so the first frames have no size to ask for.
/// The answer is cached, so each file is read once.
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
    let size = imagesize::size(path).ok()?;
    let size = (
        u32::try_from(size.width).ok()?,
        u32::try_from(size.height).ok()?,
    );
    if let Ok(mut sizes) = sizes.lock() {
        let _ = sizes.insert(path.to_path_buf(), size);
    }
    Some(size)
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

/// One sound: a play glyph, the caption Anki draws, and the file name.
///
/// Clicking the row plays the file. Where nothing can play, the same row draws
/// and the click does nothing.
fn sound_row(state: &AppState, name: &str, colors: Palette) -> El {
    media_row(
        state,
        name,
        colors,
        "[sound]",
        "Play sound",
        "Sound unavailable",
        "sound",
    )
}

/// One video: a placeholder row naming the file. Video frames cannot be
/// decoded here, so no picture draws. Clicking plays the file's sound
/// track where the collection media has one.
fn video_row(state: &AppState, name: &str, colors: Palette) -> El {
    media_row(
        state,
        name,
        colors,
        "[video]",
        "Play video sound",
        "Video sound unavailable",
        "video",
    )
}

fn media_row(
    state: &AppState,
    name: &str,
    colors: Palette,
    label: &str,
    help: &str,
    unavailable: &str,
    key_prefix: &str,
) -> El {
    let player = state.sound.clone();
    let path = media_path(&state.options.paths.media_dir, name);
    let mut row_el = row()
        .items_center()
        .min_h(44.0)
        .gap_by(Space::GROUP)
        .pad_x(Space::RELATED)
        .pad_y(Space::INLINE)
        .rounded(Rounding::Pill)
        .fill(colors.surface0)
        .cursor(Cursor::Pointer)
        // The card body is memoized, so a tooltip anchor there would never mount.
        .help(if path.is_some() {
            format!("{help}: {name}.")
        } else {
            format!("{unavailable}: {name}.")
        })
        .key(format!("{key_prefix}-{name}"))
        .child(components::icon(&icons::PLAY, 14.0, colors.mauve))
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(colors.subtext),
        )
        .child(
            text(name.to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(colors.mauve),
        );
    if let Some(path) = path {
        row_el = row_el.on_press_tx(move |_: &mut AppState, _: &mut Tx| {
            player.play(&path);
        });
    }
    row_el
}
/// Renders field value media into a column of images and sounds.
#[must_use]
pub fn media_column(
    state: &AppState,
    refs: &[MediaRef],
    colors: Palette,
    height: f32,
    max_width: f32,
) -> El {
    let mut column = col().items_center().gap_by(Space::GROUP);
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
            MediaKind::Sound => sound_row(state, &media.name, colors),
            MediaKind::Video => video_row(state, &media.name, colors),
        });
    }
    column
}

/// Extracts `<img src>` and `[sound:...]` references without changing fields.
#[must_use]
pub fn media_refs(source: &str) -> Vec<MediaRef> {
    let cleaned = without_hidden(source);
    let input = cleaned.as_str();
    let mut refs = Vec::new();
    let mut cursor = 0usize;
    while let Some(rest) = input.get(cursor..) {
        let mut candidates = Vec::new();
        for (marker, kind) in [
            ("<img ", MediaKind::Image),
            ("<audio", MediaKind::Sound),
            ("<video", MediaKind::Video),
            ("[sound:", MediaKind::Sound),
        ] {
            if let Some(at) = rest.find(marker) {
                candidates.push((at, kind));
            }
        }
        let chosen = candidates.into_iter().min_by_key(|(at, _)| *at);
        let Some((at, kind)) = chosen else {
            break;
        };
        cursor = cursor.saturating_add(at);
        let rest = input.get(cursor..).unwrap_or("");
        // Audio tags carry their file in a `src` attribute like images do.
        // Only the bracket marker takes the sound branch.
        if kind == MediaKind::Sound && rest.starts_with("[sound:") {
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
            continue;
        }
        let tag_end = rest
            .find('>')
            .map_or(rest.len(), |end| end.saturating_add(1));
        let tag = rest.get(..tag_end).unwrap_or(rest);
        let mut name = src_name(tag);
        if name.is_none() && kind != MediaKind::Image {
            // An audio or video element can carry its file on a nested
            // source tag instead of its own src attribute.
            let lower_tag = tag.to_ascii_lowercase();
            let (element, _) = tag_name(&lower_tag);
            name = source_name(input, cursor.saturating_add(tag_end), element);
        }
        if let Some(name) = name {
            refs.push(MediaRef {
                kind,
                name: decode_entities(name),
            });
        }
        cursor = cursor.saturating_add(tag_end);
    }
    refs
}

/// The `src` attribute value of one tag, quoted or bare.
fn src_name(tag: &str) -> Option<&str> {
    let after = tag.find("src=")?;
    let tail = tag.get(after.saturating_add(4)..)?;
    let quote = tail.chars().next();
    if quote == Some('"') || quote == Some('\'') {
        let mark = quote.unwrap_or('"');
        let value = tail.get(1..)?;
        let end = value.find(mark)?;
        value.get(..end)
    } else {
        tail.split(|c: char| c.is_whitespace() || c == '>').next()
    }
}

/// The `src` of the first source tag before an element closes.
fn source_name<'a>(
    input: &'a str,
    start: usize,
    element: &str,
) -> Option<&'a str> {
    let rest = input.get(start..)?;
    let lower = rest.to_ascii_lowercase();
    let close = format!("</{element}");
    let limit = lower.find(&close).unwrap_or(lower.len());
    let at = lower.get(..limit)?.find("<source")?;
    let tag_start = start.saturating_add(at);
    let tag_end = input
        .get(tag_start..)
        .and_then(|tail| tail.find('>'))
        .map(|end| tag_start.saturating_add(end).saturating_add(1))?;
    src_name(input.get(tag_start..tag_end)?)
}

/// The input with `display: none` elements removed, so hidden media
/// neither draws nor autoplays.
fn without_hidden(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut hidden: Option<(String, usize)> = None;
    let mut cursor = 0usize;
    while let Some(rest) = input.get(cursor..) {
        if let Some((hidden_name, depth)) = &mut hidden {
            if rest.starts_with('<')
                && let Some(end) = rest.find('>')
            {
                let tag = rest.get(..end.saturating_add(1)).unwrap_or("");
                let lower_tag = tag.to_ascii_lowercase();
                let (name, closing) = tag_name(&lower_tag);
                if name == hidden_name.as_str() && !tag.ends_with("/>") {
                    if closing {
                        *depth = depth.saturating_sub(1);
                        if *depth == 0 {
                            hidden = None;
                        }
                    } else {
                        *depth = depth.saturating_add(1);
                    }
                }
                cursor = cursor.saturating_add(end).saturating_add(1);
            } else {
                let character = rest.chars().next().unwrap_or_default();
                cursor = cursor.saturating_add(character.len_utf8().max(1));
            }
            continue;
        }
        if rest.starts_with('<')
            && let Some(end) = rest.find('>')
        {
            let tag = rest.get(..end.saturating_add(1)).unwrap_or("");
            let lower_tag = tag.to_ascii_lowercase();
            let (name, closing) = tag_name(&lower_tag);
            if !closing
                && hides_element(tag, &lower_tag)
                && (is_void_element(name) || tag.ends_with("/>"))
            {
                cursor = cursor.saturating_add(end).saturating_add(1);
                continue;
            }
            if !closing
                && !tag.ends_with("/>")
                && !is_void_element(name)
                && hides_element(tag, &lower_tag)
            {
                hidden = Some((name.to_owned(), 1));
                cursor = cursor.saturating_add(end).saturating_add(1);
                continue;
            }
        }
        let character = rest.chars().next().unwrap_or_default();
        if character == '\0' {
            break;
        }
        output.push(character);
        cursor = cursor.saturating_add(character.len_utf8());
    }
    output
}

#[cfg(test)]
mod tests {
    use super::{MediaKind, media_refs};

    #[test]
    fn audio_video_and_sound_refs_are_found() {
        let refs = media_refs(
            "<video src=\"clip.mp4\"></video><audio src=\"tone.mp3\"></audio>[sound:back.mp3]<img src=\"pic.png\">",
        );
        let found: Vec<(MediaKind, &str)> = refs
            .iter()
            .map(|media| (media.kind, media.name.as_str()))
            .collect();
        assert_eq!(
            found,
            vec![
                (MediaKind::Video, "clip.mp4"),
                (MediaKind::Sound, "tone.mp3"),
                (MediaKind::Sound, "back.mp3"),
                (MediaKind::Image, "pic.png"),
            ]
        );
    }

    #[test]
    fn nested_source_and_hidden_media_are_handled() {
        let refs = media_refs(
            "<video><source src=\"v.webm\"></video><div style=\"display:none\"><img src=\"hidden.png\"></div><img style=\"display:none\" src=\"hidden2.png\"><audio style=\"display:none\" src=\"hidden.mp3\"></audio><img src=\"shown.png\">",
        );
        let found: Vec<(MediaKind, &str)> = refs
            .iter()
            .map(|media| (media.kind, media.name.as_str()))
            .collect();
        assert_eq!(
            found,
            vec![
                (MediaKind::Video, "v.webm"),
                (MediaKind::Image, "shown.png"),
            ]
        );
    }
}
