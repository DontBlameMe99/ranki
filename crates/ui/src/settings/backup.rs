use ranki_format::backup::{BackupRun, LATEST_BACKUP, backup, data_dir};
use ranki_model::config::MAX_BACKUP_KEEP;
use rune::{Cursor, El, Tx};
use rune_kit as kit;

use crate::{
    app::{State as AppState, ToastKind},
    components::{self, Tip, Tone},
    icons,
    theme::{BUTTON_HEIGHT, Palette, Style},
};

use super::export;
use super::widgets::{STEPPER_WIDTH, button, card, card_kit, setting_row};

pub(super) fn backup_card(
    state: &AppState,
    colors: Palette,
    compact: bool,
) -> El {
    let style = Style::new(colors, state.theme());
    let kit = card_kit(state);
    let mut rows = vec![components::card_header(
        colors,
        &icons::ARCHIVE,
        "Export data",
        None,
    )];
    if !cfg!(target_os = "android") {
        let enabled = state.options.backup.enabled;
        let enabled_control = kit::Switch::new(enabled)
            .label("Back up on launch")
            .hide_label()
            .on_toggle(move |s: &mut AppState| set_enabled(s, !enabled))
            .build(&kit)
            .cursor(Cursor::Pointer)
            .key("backup-enabled");
        let include_media = state.options.backup.include_media;
        let keep_control =
            components::land(keep_field(state, &kit)).key("backup-keep");
        let copy = [
            format!("Newest copy at {LATEST_BACKUP}"),
            data_dir(&state.options.paths.collection)
                .display()
                .to_string(),
        ];
        rows.push(
            setting_row(
                compact,
                "Back up on launch",
                Some("Automatically exports your collection."),
                enabled_control,
                colors,
            )
            .on_press_tx(move |s: &mut AppState, _tx| {
                set_enabled(s, !enabled);
            })
            .tip_rows(copy.clone()),
        );
        rows.push(include_media_row(state, &kit, compact, colors));
        rows.push(components::text_field(setting_row(
            compact,
            "Keep backups",
            Some(
                "Older copies rotate out once this many are kept beside the newest one.",
            ),
            keep_control,
            colors,
        )));
        rows.push(
            setting_row(
                compact,
                "Back up now",
                Some(if include_media {
                    "Writes a copy of the collection and its media."
                } else {
                    "Writes a copy of the collection."
                }),
                button(
                    "backup-now",
                    &icons::ARCHIVE,
                    "Back up now",
                    Tone::Neutral,
                    style,
                    None,
                    None,
                    |s: &mut AppState, _tx: &mut Tx| back_up_now(s),
                ),
                colors,
            )
            .tip_rows(copy),
        );
    }
    rows.push(export::export_row(state, compact, colors));
    card(colors, "settings-backup", "Export data", rows)
}

#[expect(
    clippy::too_many_arguments,
    reason = "a row is its state, kit, wrapping mode, and palette"
)]
fn include_media_row(
    state: &AppState,
    kit: &kit::Kit,
    compact: bool,
    colors: Palette,
) -> El {
    let include_media = state.options.backup.include_media;
    let control = kit::Switch::new(include_media)
        .label("Include media")
        .hide_label()
        .on_toggle(move |s: &mut AppState| set_include_media(s, !include_media))
        .build(kit)
        .cursor(Cursor::Pointer)
        .key("backup-include-media");
    setting_row(
        compact,
        "Include media",
        Some(
            "Include media in automatic backups. May result in lots of storage used.",
        ),
        control,
        colors,
    )
    .on_press_tx(move |s: &mut AppState, _tx| {
        set_include_media(s, !include_media);
    })
}

fn keep_field(state: &AppState, kit: &kit::Kit) -> El {
    kit::NumberField::new(&state.settings.backup_keep)
        .label("Keep backups")
        .range(0.0..=f64::from(MAX_BACKUP_KEEP))
        .integer()
        .stepper(true)
        .suffix("copies")
        .height(BUTTON_HEIGHT)
        .width(Some(STEPPER_WIDTH))
        .on_edit(|s: &mut AppState| &mut s.settings.backup_keep)
        .on_commit(|s: &mut AppState, _| {
            if let Some(next) = s
                .settings
                .backup_keep
                .as_i64()
                .and_then(|keep| u32::try_from(keep).ok())
            {
                set_keep(s, next);
            }
            let stored = s.options.backup.keep;
            s.settings.backup_keep.set_value(Some(f64::from(stored)));
        })
        .build(kit)
}

pub fn set_enabled(state: &mut AppState, enabled: bool) {
    if state.options.backup.enabled == enabled {
        return;
    }
    state.options.backup.enabled = enabled;
    state.save_toast("Could not save backup settings");
}

pub fn set_include_media(state: &mut AppState, include_media: bool) {
    if state.options.backup.include_media == include_media {
        return;
    }
    state.options.backup.include_media = include_media;
    state.save_toast("Could not save backup settings");
}

pub fn set_keep(state: &mut AppState, keep: u32) {
    let bounded = keep.min(MAX_BACKUP_KEEP);
    if state.options.backup.keep == bounded {
        return;
    }
    state.options.backup.keep = bounded;
    state.save_toast("Could not save backup settings");
}

pub fn back_up_now(state: &mut AppState) {
    match write_now(state) {
        Ok(BackupRun::Skipped) => {
            state.toast(ToastKind::Success, "Already up to date");
        }
        Ok(BackupRun::Written(_)) => state
            .toast(ToastKind::Success, format!("Backed up to {LATEST_BACKUP}")),
        Err(error) => {
            state
                .toast(ToastKind::Error, format!("Could not back up: {error}"));
        }
    }
}

fn write_now(state: &AppState) -> Result<BackupRun, String> {
    let paths = &state.options.paths;
    backup(
        &paths.collection,
        &paths.media_dir,
        data_dir(&paths.collection),
        state.options.backup.keep,
        state.options.backup.include_media,
    )
    .map_err(|error| error.to_string())
}
