//! The add form's media control: one picker for images and sounds.

use ranki_model::media::{import_media, media_extensions, media_field};
use rune::{FileDialogOptions, Tx};

use crate::app::{State as AppState, ToastKind};

use super::fields::field_at;
use super::preview::update_preview;

/// Opens the picker and inserts the chosen file at the caret.
///
/// The file is copied into the collection media directory first, so the field
/// names media the way an imported card does.
pub(super) fn upload_media(index: usize, tx: &mut Tx) {
    let extensions = media_extensions();
    let options = FileDialogOptions {
        title: "Add media".to_owned(),
        ..FileDialogOptions::default()
    }
    .filter("Images and sounds", &extensions);
    tx.open_file(options, move |s: &mut AppState, result, _tx| {
        let Some(path) = result.ok().flatten() else {
            return;
        };
        let media_dir = s.options.paths.media_dir.clone();
        match import_media(&path, &media_dir) {
            Ok(name) => {
                let markup = media_field(&name);
                field_at(&mut s.add, index).insert(&markup);
                update_preview(s);
            }
            Err(error) => {
                s.toast(
                    ToastKind::Error,
                    format!("Could not add media: {error}"),
                );
            }
        }
    });
}
