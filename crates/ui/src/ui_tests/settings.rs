use super::{Rt, STEP, click_key, create_collection, no_save, seed};
use crate::{
    SettingsSaver, ThemeChoice,
    app::{Launch, State, View},
};
use ranki_model::Settings;
use ranki_model::config::apply_ui_settings;
use std::sync::{Arc, Mutex};

#[test]
fn settings_and_the_window_state_survive_a_restart() -> Result<(), String> {
    let writes: Arc<Mutex<Vec<Settings>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&writes);
    let saver: SettingsSaver = Arc::new(move |settings| {
        sink.lock()
            .map_err(|error| error.to_string())?
            .push(settings.clone());
        Ok(())
    });
    let mut f = seed(1, saver)?;
    let deck = f.deck;
    assert!(
        writes.lock().map_err(|error| error.to_string())?.is_empty(),
        "launch must not overwrite the saved state"
    );

    f.rt.update(|state, _tx| {
        state.options.theme = ThemeChoice::Light;
        state.options.reduce_motion = Some(true);
        state.options.sync.auto = false;
        state.options.ui_state.nav_width = Some(222.0);
        state.add.deck_id = Some(deck);
    });
    f.rt.frame(STEP);

    let values = writes.lock().map_err(|error| error.to_string())?;
    assert_eq!(values.len(), 1, "one frame saves all changes together");
    let snapshot = values
        .last()
        .cloned()
        .ok_or_else(|| String::from("no save"))?;
    drop(values);

    assert_eq!(snapshot.theme, ThemeChoice::Light);
    assert_eq!(snapshot.reduce_motion, Some(true));
    assert!(!snapshot.sync.auto);
    assert_eq!(snapshot.ui_state.nav_width, Some(222.0));
    assert_eq!(snapshot.ui_state.add_card_deck, Some(deck));

    f.rt.frame(STEP);
    assert_eq!(
        writes.lock().map_err(|error| error.to_string())?.len(),
        1,
        "an unchanged frame does not write again"
    );

    let (dir, store, _, _) = create_collection(0)?;
    let mut config = ranki_model::Config::default();
    assert!(apply_ui_settings(&mut config, &snapshot));
    config.sync.enabled = snapshot.sync.enabled;
    config.sync.auto_sync = snapshot.sync.auto;
    config.sync.username.clone_from(&snapshot.sync.username);
    let mut options =
        ranki_model::Settings::resolve(&config, snapshot.paths.clone());
    options.ui_state = snapshot.ui_state.clone();
    let restored = State::launch(Launch {
        store: Box::new(store),
        options,
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
        shared_update: None,
    });
    assert_eq!(restored.options.theme, ThemeChoice::Light);
    assert_eq!(restored.options.reduce_motion, Some(true));
    assert!(!restored.options.sync.auto);
    assert_eq!(
        restored.nav.width(&restored),
        222.0,
        "the rail restores the width it was left at"
    );
    assert_eq!(
        restored.options.ui_state.add_card_deck,
        Some(deck),
        "the Add Card form keeps the deck it added to"
    );
    drop(dir);
    Ok(())
}

fn click_scrolled(rt: &mut Rt, key: &str) -> Result<(), String> {
    let bottom = rt.state.height - 48.0;
    for _ in 0..40 {
        let (_, y) = rt
            .find(key)
            .ok_or_else(|| format!("no element with key {key}"))?;
        if y > 64.0 && y < bottom {
            break;
        }
        let dy = if y >= bottom { -140.0 } else { 140.0 };
        rt.wheel(rt.state.width * 0.5, rt.state.height * 0.5, dy);
        rt.frame(0.05);
    }
    click_key(rt, key)
}

#[test]
fn include_media_switch_saves_the_backup_setting() -> Result<(), String> {
    let writes: Arc<Mutex<Vec<Settings>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&writes);
    let saver: SettingsSaver = Arc::new(move |settings| {
        sink.lock()
            .map_err(|error| error.to_string())?
            .push(settings.clone());
        Ok(())
    });
    let mut f = seed(1, saver)?;
    f.rt.update(|state, tx| state.goto(View::Settings, tx));
    f.rt.frame(0.0);
    f.rt.frame(0.5);
    assert!(!f.rt.state.options.backup.include_media);

    click_scrolled(&mut f.rt, "backup-include-media")?;
    assert!(f.rt.state.options.backup.include_media);
    let values = writes.lock().map_err(|error| error.to_string())?;
    let snapshot = values
        .last()
        .cloned()
        .ok_or_else(|| String::from("no save"))?;
    assert!(snapshot.backup.include_media);
    drop(values);

    click_scrolled(&mut f.rt, "backup-include-media")?;
    assert!(!f.rt.state.options.backup.include_media);
    let values = writes.lock().map_err(|error| error.to_string())?;
    let snapshot = values
        .last()
        .cloned()
        .ok_or_else(|| String::from("no save"))?;
    assert!(!snapshot.backup.include_media);
    Ok(())
}
