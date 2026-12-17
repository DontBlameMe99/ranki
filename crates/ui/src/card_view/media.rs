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
use crate::theme::{self, Bordered, Palette, Rounding};

type SizeMap = HashMap<PathBuf, (u32, u32)>;

pub(super) const ROW_HEIGHT: f32 = 56.0;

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

#[must_use]
pub fn media_path(media_dir: &Path, name: &str) -> Option<PathBuf> {
    let path = Path::new(name);
    let mut components = path.components();
    let single = matches!(components.next(), Some(Component::Normal(_)))
        && components.next().is_none();
    single.then(|| media_dir.join(path))
}

#[must_use]
pub fn picture_size(path: &Path) -> Option<(u32, u32)> {
    static SIZES: OnceLock<Mutex<SizeMap>> = OnceLock::new();
    let cache = SIZES.get_or_init(|| Mutex::new(SizeMap::new()));
    if let Some(size) = cache
        .lock()
        .ok()
        .and_then(|entries| entries.get(path).copied())
    {
        return Some(size);
    }
    let raw = imagesize::size(path).ok()?;
    let size = (
        u32::try_from(raw.width).ok()?,
        u32::try_from(raw.height).ok()?,
    );
    if let Ok(mut entries) = cache.lock() {
        let _ = entries.insert(path.to_path_buf(), size);
    }
    Some(size)
}

pub struct MediaView<'a> {
    state: &'a AppState,
    colors: Palette,
    height: f32,
    max_width: f32,
}

impl<'a> MediaView<'a> {
    #[must_use]
    pub const fn new(state: &'a AppState, colors: Palette) -> Self {
        Self {
            state,
            colors,
            height: 0.0,
            max_width: 0.0,
        }
    }

    #[must_use]
    pub const fn size(mut self, height: f32, max_width: f32) -> Self {
        self.height = height;
        self.max_width = max_width;
        self
    }

    #[must_use]
    pub fn column(self, refs: &[MediaRef]) -> El {
        let mut column = col().items_center().gap_by(Space::GROUP);
        for media in refs {
            column = column.child(self.entry(media));
        }
        column
    }

    fn entry(&self, media: &MediaRef) -> El {
        match media.kind {
            MediaKind::Image => self.image(&media.name),
            MediaKind::Sound => self.row(&media.name, MediaRow::Sound),
            MediaKind::Video => self.row(&media.name, MediaRow::Video),
        }
    }

    fn image(&self, name: &str) -> El {
        let Some(path) = media_path(&self.state.options.paths.media_dir, name)
        else {
            return self.unavailable();
        };
        let Some(images) = self.state.images.as_ref() else {
            return self.unavailable();
        };
        let pixels = images.file(path, self.height, 1.0).pixels().clone();
        el().w(self.max_width.clamp(0.0, 520.0))
            .h(self.height)
            .pixels_fit(&pixels, SurfaceFit::Fit)
    }

    fn unavailable(&self) -> El {
        text("Media unavailable")
            .font(TextStyle::new(12.0, 400.0))
            .color(self.colors.subtext)
            .h(self.height)
            .center()
    }

    fn row(&self, name: &str, kind: MediaRow) -> El {
        let path = media_path(&self.state.options.paths.media_dir, name);
        let help = if path.is_some() {
            format!("{}: {name}.", kind.help())
        } else {
            format!("{}: {name}.", kind.unavailable())
        };
        let on_press = path.as_deref().map(|resolved| self.press(resolved));
        let width = self.max_width.clamp(0.0, 360.0);
        let mut row_el = row()
            .items_center()
            .w(width)
            .min_h(ROW_HEIGHT)
            .gap_by(Space::RELATED)
            .pad_x(Space::BLOCK)
            .pad_y(Space::GROUP)
            .rounded(Rounding::Control)
            .fill(self.colors.surface1)
            .cursor(Cursor::Pointer)
            .help(help)
            .key(format!("{}-{name}", kind.prefix()))
            .child(
                row()
                    .size(40.0, 40.0)
                    .items_center()
                    .justify_center()
                    .rounded(Rounding::Pill)
                    .fill(theme::alpha(self.colors.mauve, 0.16))
                    .child(components::icon(
                        &icons::PLAY_FILLED,
                        18.0,
                        self.colors.mauve,
                    )),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .items_start()
                    .gap_by(Space::NONE)
                    .child(
                        text(name.to_owned())
                            .font(TextStyle::new(15.0, 600.0))
                            .color(self.colors.text)
                            .truncate()
                            .help_when_truncated(name),
                    )
                    .child(
                        text(kind.label().to_owned())
                            .font(TextStyle::new(12.0, 500.0))
                            .color(self.colors.subtext),
                    ),
            );
        if let Some(handler) = on_press {
            row_el = row_el.on_press_tx(handler);
        }
        row_el
    }

    fn press(&self, path: &Path) -> impl Fn(&mut AppState, &mut Tx) + 'static {
        let player = self.state.sound.clone();
        let resolved = path.to_path_buf();
        move |_: &mut AppState, _: &mut Tx| {
            player.play(&resolved);
        }
    }
}

#[derive(Clone, Copy)]
enum MediaRow {
    Sound,
    Video,
}

impl MediaRow {
    const fn label(self) -> &'static str {
        match self {
            Self::Sound => "Sound",
            Self::Video => "Video",
        }
    }

    const fn help(self) -> &'static str {
        match self {
            Self::Sound => "Play sound",
            Self::Video => "Play video sound",
        }
    }

    const fn unavailable(self) -> &'static str {
        match self {
            Self::Sound => "Sound unavailable",
            Self::Video => "Video sound unavailable",
        }
    }

    const fn prefix(self) -> &'static str {
        match self {
            Self::Sound => "sound",
            Self::Video => "video",
        }
    }
}

#[must_use]
pub fn media_refs(source: &str) -> Vec<MediaRef> {
    let cleaned = without_hidden(source);
    let mut scanner = MediaScanner {
        input: &cleaned,
        cursor: 0,
        refs: Vec::new(),
    };
    scanner.scan();
    scanner.refs
}

struct MediaScanner<'a> {
    input: &'a str,
    cursor: usize,
    refs: Vec<MediaRef>,
}

impl MediaScanner<'_> {
    fn scan(&mut self) {
        while self.advance() {}
    }

    fn advance(&mut self) -> bool {
        let Some(rest) = self.input.get(self.cursor..) else {
            return false;
        };
        let Some((at, kind)) = next_media_marker(rest) else {
            return false;
        };
        self.cursor = self.cursor.saturating_add(at);
        let tag_rest = self.input.get(self.cursor..).unwrap_or("");
        if kind == MediaKind::Sound && tag_rest.starts_with("[sound:") {
            return self.push_sound(tag_rest);
        }
        self.push_tag(tag_rest, kind);
        true
    }

    fn push_sound(&mut self, tag_rest: &str) -> bool {
        let tail = tag_rest.get(7..).unwrap_or("");
        let Some(end) = tail.find(']') else {
            return false;
        };
        let name = tail.get(..end).unwrap_or("");
        self.refs.push(MediaRef {
            kind: MediaKind::Sound,
            name: name.to_owned(),
        });
        self.cursor = self
            .cursor
            .saturating_add(7)
            .saturating_add(end)
            .saturating_add(1);
        true
    }

    fn push_tag(&mut self, tag_rest: &str, kind: MediaKind) {
        let tag_end = tag_rest
            .find('>')
            .map_or(tag_rest.len(), |end| end.saturating_add(1));
        let tag = tag_rest.get(..tag_end).unwrap_or(tag_rest);
        let mut found = src_name(tag);
        if found.is_none() && kind != MediaKind::Image {
            let lower_tag = tag.to_ascii_lowercase();
            let (element, _) = tag_name(&lower_tag);
            found = source_name(
                self.input,
                self.cursor.saturating_add(tag_end),
                element,
            );
        }
        if let Some(name) = found {
            self.refs.push(MediaRef {
                kind,
                name: decode_entities(name),
            });
        }
        self.cursor = self.cursor.saturating_add(tag_end);
    }
}

fn next_media_marker(rest: &str) -> Option<(usize, MediaKind)> {
    [
        ("<img ", MediaKind::Image),
        ("<audio", MediaKind::Sound),
        ("<video", MediaKind::Video),
        ("[sound:", MediaKind::Sound),
    ]
    .into_iter()
    .filter_map(|(marker, kind)| rest.find(marker).map(|at| (at, kind)))
    .min_by_key(|(at, _)| *at)
}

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

fn without_hidden(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut filter = HiddenFilter::default();
    let mut cursor = 0usize;
    while let Some(rest) = input.get(cursor..) {
        if let Some(consumed) = filter.step(rest) {
            cursor = cursor.saturating_add(consumed);
            continue;
        }
        if filter.is_hidden() {
            let character = rest.chars().next().unwrap_or_default();
            cursor = cursor.saturating_add(character.len_utf8().max(1));
            continue;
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

#[derive(Default)]
struct HiddenFilter {
    current: Option<(String, usize)>,
}

impl HiddenFilter {
    const fn is_hidden(&self) -> bool {
        self.current.is_some()
    }

    fn step(&mut self, rest: &str) -> Option<usize> {
        let consumed = match &mut self.current {
            Some((name, depth)) => consume_hidden(rest, name, depth),
            None => consume_opening(rest, &mut self.current),
        };
        if self.current.as_ref().is_some_and(|(_, depth)| *depth == 0) {
            self.current = None;
        }
        consumed
    }
}

fn consume_opening(
    rest: &str,
    hidden: &mut Option<(String, usize)>,
) -> Option<usize> {
    if !rest.starts_with('<') {
        return None;
    }
    let end = rest.find('>')?;
    let tag = rest.get(..end.saturating_add(1)).unwrap_or("");
    let lower_tag = tag.to_ascii_lowercase();
    let (name, closing) = tag_name(&lower_tag);
    if closing || !hides_element(tag, &lower_tag) {
        return None;
    }
    if is_void_element(name) || tag.ends_with("/>") {
        return Some(end.saturating_add(1));
    }
    *hidden = Some((name.to_owned(), 1));
    Some(end.saturating_add(1))
}

fn consume_hidden(rest: &str, name: &str, depth: &mut usize) -> Option<usize> {
    if !rest.starts_with('<') {
        return None;
    }
    let end = rest.find('>')?;
    let tag = rest.get(..end.saturating_add(1)).unwrap_or("");
    let lower_tag = tag.to_ascii_lowercase();
    let (tag_element, closing) = tag_name(&lower_tag);
    if tag_element == name && !tag.ends_with("/>") {
        *depth = if closing {
            (*depth).saturating_sub(1)
        } else {
            (*depth).saturating_add(1)
        };
    }
    Some(end.saturating_add(1))
}

#[cfg(test)]
mod tests {
    use super::{MediaKind, media_refs};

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
}
