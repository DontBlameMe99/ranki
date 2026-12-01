//! Card media: the markup that places a file, and the import into the
//! collection media directory those files live in.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

use crate::occlusion::{IMAGE_EXTENSIONS, image_field, is_image_name};

/// Extensions the player decodes, so these are the ones the picker offers.
pub const SOUND_EXTENSIONS: [&str; 5] = ["mp3", "wav", "flac", "ogg", "oga"];

/// True for file names the player reads as sound.
#[must_use]
pub fn is_sound_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        SOUND_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension))
    })
}

/// Anki's sound markup for a stored file name.
#[must_use]
pub fn sound_field(name: &str) -> String {
    format!("[sound:{name}]")
}

/// The markup that places a stored file in a field.
#[must_use]
pub fn media_field(name: &str) -> String {
    if is_image_name(name) {
        image_field(name)
    } else {
        sound_field(name)
    }
}

/// Copies any card media file into the collection media directory.
///
/// # Errors
///
/// Returns an error for a missing, unsupported, or unsafe file name, or when
/// the copy into `media_dir` fails.
pub fn import_media(source: &Path, media_dir: &Path) -> io::Result<String> {
    import(
        source,
        media_dir,
        &media_extensions(),
        "choose an image or a sound file",
    )
}

/// The extensions card media may use, images first.
#[must_use]
pub fn media_extensions() -> Vec<&'static str> {
    IMAGE_EXTENSIONS
        .iter()
        .chain(SOUND_EXTENSIONS.iter())
        .copied()
        .collect()
}

/// Copies `source` into `media_dir` when its extension is one of `extensions`,
/// and returns the stored name.
///
/// An existing name gets a numeric suffix so uploads never overwrite media.
/// A sound name may not hold brackets, because `[sound:...]` ends at the first
/// one, so only sounds are refused for them.
#[expect(
    clippy::too_many_arguments,
    reason = "a copy needs its source, its target, what it takes, and how to say no"
)]
pub(crate) fn import(
    source: &Path,
    media_dir: &Path,
    extensions: &[&str],
    wanted: &str,
) -> io::Result<String> {
    let invalid =
        |message: &str| io::Error::new(ErrorKind::InvalidInput, message);
    let name = source
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| invalid("invalid media file name"))?;
    let accepted = name.rsplit_once('.').is_some_and(|(_, extension)| {
        extensions
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension))
    });
    if !accepted {
        return Err(invalid(wanted));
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
    use super::{
        import_media, is_sound_name, media_extensions, media_field, sound_field,
    };
    use crate::occlusion::import_image;
    use std::fs;
    use std::path::{Path, PathBuf};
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
    fn a_sound_name_is_the_ones_the_player_reads() {
        assert!(is_sound_name("beep.mp3"));
        assert!(is_sound_name("BEAT.WAV"));
        assert!(is_sound_name("tone.flac"));
        assert!(!is_sound_name("diagram.png"));
        assert!(!is_sound_name("sound"));
        assert!(!is_sound_name("so[und.mp3]"));
    }

    #[test]
    fn the_picker_offers_images_and_sounds() {
        let extensions = media_extensions();
        assert!(extensions.contains(&"png"), "{extensions:?}");
        assert!(extensions.contains(&"mp3"), "{extensions:?}");
        assert_eq!(extensions.len(), 13, "{extensions:?}");
    }

    #[test]
    fn media_markup_names_an_image_or_a_sound() {
        assert_eq!(media_field("beep.mp3"), "[sound:beep.mp3]");
        assert_eq!(media_field("diagram.png"), "<img src=\"diagram.png\">");
        assert_eq!(media_field("say \"hi\".mp3"), "[sound:say \"hi\".mp3]");
        assert_eq!(sound_field("beep.mp3"), "[sound:beep.mp3]");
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

    #[test]
    fn an_image_imports_through_the_same_copy() {
        let root = scratch("image");
        let media = root.join("collection.media");
        let source = root.join("shot[1].png");
        fs::write(&source, b"pixels").expect("image");

        let stored = import_image(&source, &media).expect("copy image");
        assert_eq!(stored, "shot[1].png", "only sound names refuse brackets");
        assert_eq!(fs::read(media.join(&stored)).expect("stored"), b"pixels");
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_file_that_is_not_media_is_refused() {
        let root = scratch("refuse");
        let media = root.join("collection.media");
        let source = root.join("collection.anki2");
        fs::write(&source, b"database").expect("write");

        assert!(import_media(&source, &media).is_err());
        assert!(
            !Path::new(&media).exists(),
            "a refused file creates no media directory"
        );
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_sound_name_with_a_bracket_is_refused() {
        let root = scratch("bracket");
        let media = root.join("collection.media");
        let source = root.join("be[ep.mp3");
        fs::write(&source, b"sound").expect("write");

        assert!(import_media(&source, &media).is_err());
        fs::remove_dir_all(&root).expect("cleanup");
    }
}
