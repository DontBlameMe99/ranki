use ranki_format::backup::{BackupRun, BackupStore, LATEST_BACKUP, data_dir};
use ranki_model::config::MAX_BACKUP_KEEP;
use rune::{Cursor, El, Tx};
use rune_kit as kit;

use crate::{
    app::{State as AppState, ToastKind},
    components::{self, BuildButton as _, Tip, Tone},
    icons,
    theme::{BUTTON_HEIGHT, Palette, Style},
};

use super::export;
use super::widgets::{
    STEPPER_WIDTH, SettingCopy, SettingsCardKind, SettingsView, card_kit,
};

pub(super) fn backup_card(
    state: &AppState,
    colors: Palette,
    compact: bool,
) -> El {
    let style = Style::new(colors, state.theme());
    let kit = card_kit(state);
    let view = SettingsView { colors, compact };
    let mut rows = vec![
        components::CardHeader::new(colors, &icons::ARCHIVE, "Export data")
            .build(),
    ];
    if !cfg!(target_os = "android") {
        let enabled = state.options.backup.enabled;
        let enabled_control = kit::Switch::new(enabled)
            .label("Back up on launch")
            .hide_label()
            .on_toggle(move |s: &mut AppState| set_enabled(s, !enabled))
            .build(&kit)
            .cursor(Cursor::Pointer)
            .key("backup-enabled");
        let keep_control =
            components::land(keep_field(state, &kit)).key("backup-keep");
        let copy = [
            format!("Newest copy at {LATEST_BACKUP}"),
            data_dir(&state.options.paths.collection)
                .display()
                .to_string(),
        ];
        rows.push(
            view.row(SettingCopy::BackUpOnLaunch, enabled_control)
                .on_press_tx(move |s: &mut AppState, _tx| {
                    set_enabled(s, !enabled);
                })
                .tip_rows(copy.clone()),
        );
        rows.push(include_media_row(&view, state, &kit));
        rows.push(components::text_field(
            view.row(SettingCopy::KeepBackups, keep_control),
        ));
        let back_up =
            components::Button::new(style, Tone::Neutral, &icons::ARCHIVE)
                .app("Back up now")
                .key("backup-now")
                .on_press_tx(|s: &mut AppState, _tx: &mut Tx| {
                    back_up_now(s);
                });
        rows.push(view.row(SettingCopy::BackUpNow, back_up).tip_rows(copy));
    }
    rows.push(export::export_row(state, compact, colors));
    view.card(SettingsCardKind::Backup, rows)
}

fn include_media_row(
    view: &SettingsView,
    state: &AppState,
    kit: &kit::Kit,
) -> El {
    let include_media = state.options.backup.include_media;
    let control = kit::Switch::new(include_media)
        .label("Include media")
        .hide_label()
        .on_toggle(move |s: &mut AppState| set_include_media(s, !include_media))
        .build(kit)
        .cursor(Cursor::Pointer)
        .key("backup-include-media");
    view.row(SettingCopy::IncludeMedia, control).on_press_tx(
        move |s: &mut AppState, _tx| {
            set_include_media(s, !include_media);
        },
    )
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
    let source =
        ranki_format::CollectionFiles::new(&paths.collection, &paths.media_dir);
    BackupStore::new(
        data_dir(&paths.collection),
        state.options.backup.keep,
        state.options.backup.include_media,
    )
    .run(&source)
    .map_err(|error| error.to_string())
}
