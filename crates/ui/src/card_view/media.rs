//! Card media: the images and sounds a field names, and how they draw.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use rune::{Cursor, El, SurfaceFit, TextStyle, Tx, col, el, row, text};

use crate::app::State as AppState;
use crate::card_view::markup::inline::decode_entities;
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
    let player = state.sound.clone();
    let path = media_path(&state.options.paths.media_dir, name);
    let mut row_el = row()
        .items_center()
        .gap_by(Space::GROUP)
        .pad_x(Space::RELATED)
        .pad_y(Space::INLINE)
        .rounded(Rounding::Pill)
        .fill(colors.surface0)
        .cursor(Cursor::Pointer)
        // The card body is memoized, so a tooltip anchor there would never mount.
        .help(String::from("Play sound"))
        .key(format!("sound-{name}"))
        .child(components::icon(&icons::PLAY, 14.0, colors.mauve))
        .child(
            text("[sound]")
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
    use super::{MediaKind, media_column, media_refs, picture_size};
    use crate::{
        Options, SettingsSaver,
        app::{Launch, State},
        card_view::markup::inline::decode_entities,
        sound,
    };
    use ranki_model::media::media_field;
    use rune::{Cx, El, Env, Runtime};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process;
    use std::sync::{Arc, Mutex};

    /// Every fixture came out of an image encoder, so the size is read from the
    /// same bytes a card points at. The sizes differ per file, so a header
    /// parsed as the wrong format cannot pass.
    fn fixture(name: &str) -> Option<(u32, u32)> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join(name);
        picture_size(&path)
    }

    #[test]
    fn reads_the_size_from_every_format_a_card_uses() {
        let sizes = [
            ("card.png", (12, 8)),
            ("card.gif", (10, 6)),
            // The size sits behind the tables, as it does in a photograph.
            ("card.jpg", (9, 7)),
            // And behind an 8 KiB EXIF block here.
            ("card-exif.jpg", (7, 5)),
            ("card-vp8.webp", (6, 4)),
            ("card-vp8l.webp", (5, 3)),
            ("card-vp8x.webp", (4, 2)),
        ];
        for (name, size) in sizes {
            assert_eq!(fixture(name), Some(size), "{name}");
        }
    }

    #[test]
    fn a_file_that_is_not_an_image_has_no_size() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("card.png");
        std::fs::write(&path, b"not an image").expect("write fixture");
        assert_eq!(picture_size(&path), None);
    }

    #[test]
    fn extracts_images_and_sounds_in_the_order_they_appear() {
        let refs = media_refs(
            "<img src=\"flag.png\"> gap [sound:beep.mp3]<br>[sound:say&#39;.ogg]",
        );
        let kinds = refs
            .iter()
            .map(|media| (media.kind, media.name.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            kinds,
            [
                (MediaKind::Image, "flag.png"),
                (MediaKind::Sound, "beep.mp3"),
                (MediaKind::Sound, "say&#39;.ogg"),
            ]
        );
        assert!(
            media_refs("no media here").is_empty(),
            "plain text names nothing"
        );
    }

    #[test]
    fn the_markup_the_add_form_inserts_reads_back_as_its_media() {
        for name in ["diagram.png", "beep.mp3"] {
            let inserted = media_field(name);
            let refs = media_refs(&inserted);
            assert_eq!(refs.len(), 1, "{inserted}");
            assert_eq!(refs[0].name, name, "{inserted}");
        }
        assert_eq!(media_field("beep.mp3"), "[sound:beep.mp3]");
        assert_eq!(decode_entities("say&#39;.ogg"), "say'.ogg");
    }

    /// A sink that records what a click asked for, standing in for the device.
    #[derive(Default)]
    struct Recorder {
        played: Arc<Mutex<Vec<String>>>,
        playing: Arc<Mutex<Option<PathBuf>>>,
    }

    impl sound::Sink for Recorder {
        fn play(&self, path: PathBuf) {
            if let Ok(mut played) = self.played.lock() {
                played.push(
                    path.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                );
            }
            if let Ok(mut playing) = self.playing.lock() {
                *playing = Some(path);
            }
        }

        fn stop(&self) {
            if let Ok(mut playing) = self.playing.lock() {
                *playing = None;
            }
        }

        fn playing(&self) -> Option<PathBuf> {
            self.playing.lock().ok().and_then(|playing| playing.clone())
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(".tmp")
            .join(format!("card-media-{name}-{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch directory");
        dir
    }

    fn state(dir: &Path, sink: Arc<dyn sound::Sink>) -> State {
        let path = dir.join("collection.anki2");
        let store = ranki_storage::Collection::create(&path).expect("create");
        let mut options = Options::default();
        options.paths.collection = path;
        options.paths.media_dir = dir.join("collection.media");
        let save: SettingsSaver = Arc::new(|_| Ok(()));
        let mut state = State::launch(Launch {
            store: Box::new(store),
            options,
            save_settings: save,
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
            shared_update: None,
        });
        state.sound = sound::Player::with_sink(sink);
        state
    }

    fn sound_column(state: &State, _cx: &mut Cx<State>) -> El {
        let refs = media_refs("[sound:beep.mp3]");
        media_column(state, &refs, state.colors(), 40.0, 300.0)
    }

    fn click(rt: &mut Runtime<State>, key: &str) {
        let rect = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        rt.pointer_down(rect.0, rect.1);
        rt.pointer_up(rect.0, rect.1);
        rt.frame(0.0);
    }

    #[test]
    fn clicking_a_sound_row_plays_it() {
        let dir = scratch("click");
        let recorder = Recorder::default();
        let played = Arc::clone(&recorder.played);
        let path = dir.join("collection.media");
        fs::create_dir_all(&path).expect("media directory");
        fs::write(path.join("beep.mp3"), b"sound").expect("sound file");
        let state = state(&dir, Arc::new(recorder));

        let mut rt = Runtime::new(
            state,
            sound_column,
            (320.0, 120.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        click(&mut rt, "sound-beep.mp3");
        assert_eq!(
            played.lock().expect("played").as_slice(),
            ["beep.mp3"],
            "the row asks for the file it names"
        );
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn clicking_the_row_again_stops_the_sound() {
        let dir = scratch("toggle");
        let recorder = Recorder::default();
        let played = Arc::clone(&recorder.played);
        let playing = Arc::clone(&recorder.playing);
        let media_dir = dir.join("collection.media");
        fs::create_dir_all(&media_dir).expect("media directory");
        fs::write(media_dir.join("beep.mp3"), b"sound").expect("sound file");
        let state = state(&dir, Arc::new(recorder));

        let mut rt = Runtime::new(
            state,
            sound_column,
            (320.0, 120.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        click(&mut rt, "sound-beep.mp3");
        click(&mut rt, "sound-beep.mp3");
        assert_eq!(
            played.lock().expect("played").as_slice(),
            ["beep.mp3"],
            "the second click asks for silence, not another play"
        );
        assert!(
            playing.lock().expect("playing").is_none(),
            "the row is quiet again"
        );
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_silent_player_draws_the_same_row_and_a_click_does_nothing() {
        let dir = scratch("silent");
        let recorder = Recorder::default();
        let played = Arc::clone(&recorder.played);
        let mut silent = state(&dir, Arc::new(recorder));
        silent.sound = sound::Player::silent();

        let mut rt = Runtime::new(
            silent,
            sound_column,
            (320.0, 120.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(
            rt.find("sound-beep.mp3").is_some(),
            "the caption row still draws"
        );
        click(&mut rt, "sound-beep.mp3");
        assert!(
            played.lock().expect("played").is_empty(),
            "a player with no sink swallows the click"
        );
        fs::remove_dir_all(&dir).expect("cleanup");
    }
}
