use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

pub const SOUND_EXTENSIONS: [&str; 5] = ["mp3", "wav", "flac", "ogg", "oga"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaKind {
    Image,
    ImageOrSound,
}

impl MediaKind {
    fn accepts(self, extension: &str) -> bool {
        let image = IMAGE_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension));
        if image || matches!(self, Self::Image) {
            return image;
        }
        SOUND_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension))
    }

    const fn rejection(self) -> &'static str {
        match self {
            Self::Image => "choose an image file",
            Self::ImageOrSound => "choose an image or a sound file",
        }
    }
}

#[must_use]
pub fn is_sound_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        SOUND_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension))
    })
}

#[must_use]
pub fn sound_field(name: &str) -> String {
    format!("[sound:{name}]")
}

pub const IMAGE_EXTENSIONS: [&str; 8] =
    ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "avif"];

#[must_use]
pub fn is_image_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        IMAGE_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension))
    })
}

#[must_use]
pub fn image_field(name: &str) -> String {
    let escaped = name.replace('&', "&amp;").replace('"', "&quot;");
    format!("<img src=\"{escaped}\">")
}

#[must_use]
pub fn media_field(name: &str) -> String {
    if is_image_name(name) {
        image_field(name)
    } else {
        sound_field(name)
    }
}

pub fn import_media(source: &Path, media_dir: &Path) -> io::Result<String> {
    import(source, media_dir, MediaKind::ImageOrSound)
}

#[must_use]
pub fn media_extensions() -> Vec<&'static str> {
    IMAGE_EXTENSIONS
        .iter()
        .chain(SOUND_EXTENSIONS.iter())
        .copied()
        .collect()
}

pub(crate) fn import(
    source: &Path,
    media_dir: &Path,
    kind: MediaKind,
) -> io::Result<String> {
    let invalid =
        |message: &str| io::Error::new(ErrorKind::InvalidInput, message);
    let name = source
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| invalid("invalid media file name"))?;
    let accepted = name
        .rsplit_once('.')
        .is_some_and(|(_, extension)| kind.accepts(extension));
    if !accepted {
        return Err(invalid(kind.rejection()));
    }
    let bracketed = is_sound_name(name) && name.contains(['[', ']']);
    if bracketed || name.contains(['\\', '"', '<', '>']) {
        return Err(invalid("unsafe media file name"));
    }
    let (stem, extension) = name
        .rsplit_once('.')
        .ok_or_else(|| invalid("invalid media file name"))?;

    fs::create_dir_all(media_dir)?;
    let mut stored = name.to_owned();
    let mut suffix: u32 = 2;
    while media_dir.join(&stored).exists() {
        stored = format!("{stem}-{suffix}.{extension}");
        suffix = suffix
            .checked_add(1)
            .ok_or_else(|| invalid("too many duplicate media names"))?;
    }
    fs::copy(source, media_dir.join(&stored))?;
    Ok(stored)
}

#[cfg(test)]
mod tests {
    use super::import_media;
    use std::fs;
    use std::path::PathBuf;
    use std::process;

    fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(".tmp")
            .join(format!("media-{name}-{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch directory");
        dir
    }

    #[test]
    fn importing_media_copies_it_under_a_name_nothing_holds() {
        let root = scratch("import");
        let media = root.join("collection.media");
        fs::create_dir_all(&media).expect("media dir");
        fs::write(media.join("beep.mp3"), b"old").expect("old sound");
        let source = root.join("beep.mp3");
        fs::write(&source, b"new").expect("new sound");

        let stored = import_media(&source, &media).expect("copy sound");
        assert_eq!(stored, "beep-2.mp3");
        assert_eq!(fs::read(media.join(&stored)).expect("stored"), b"new");
        assert_eq!(fs::read(media.join("beep.mp3")).expect("old"), b"old");
        fs::remove_dir_all(&root).expect("cleanup");
    }
}
