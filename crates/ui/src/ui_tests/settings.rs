//! Settings screen: the navigation shell and saved preferences.

use super::{
    EPS, STEP, by_key, click_label, create_collection, no_save, runtime_at,
    seed,
};
use crate::{
    SettingsSaver, ThemeChoice, add_card,
    app::{Launch, State, UiAction, View, dispatch},
};
use ranki_model::Settings;
use std::sync::{Arc, Mutex};

#[test]
fn picking_a_theme_segment_saves_the_setting() -> Result<(), String> {
    let saved_settings: Arc<Mutex<Vec<Settings>>> =
        Arc::new(Mutex::new(Vec::new()));
    let saver: SettingsSaver = Arc::new({
        let sink = Arc::clone(&saved_settings);
        move |settings| {
            sink.lock()
                .map_err(|error| error.to_string())?
                .push(settings.clone());
            Ok(())
        }
    });
    let mut f = seed(1, saver)?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
    f.rt.frame(STEP);
    assert_eq!(f.rt.state.view, View::Settings);

    click_label(&mut f.rt, "Light")?;
    assert_eq!(f.rt.state.options.theme, ThemeChoice::Light);
    let values = saved_settings.lock().map_err(|error| error.to_string())?;
    assert_eq!(
        values.last().map(|settings| settings.theme),
        Some(ThemeChoice::Light)
    );
    Ok(())
}

#[test]
fn settings_keeps_the_navigation_shell() -> Result<(), String> {
    let mut f = seed(0, no_save())?;
    f.rt.update(|state, tx| dispatch(state, UiAction::OpenSettings, tx));
    f.rt.frame(STEP);

    let rail = by_key(&f.rt, "nav-rail");
    let scroll = by_key(&f.rt, "settings-scroll");
    assert!(
        scroll.rect[0] >= rail.rect[0] + rail.rect[2],
        "settings overlaps the nav rail"
    );

    let mut mobile = runtime_at(f.rt.state, (390.0, 844.0));
    mobile.frame(STEP);
    let bar = by_key(&mobile, "mobile-nav");
    let scroll = by_key(&mobile, "settings-scroll");
    assert!(
        scroll.rect[1] + scroll.rect[3] <= bar.rect[1] + EPS,
        "settings overlaps the mobile tab bar"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one test covers one save and restore cycle end to end"
)]
fn every_window_change_is_saved_once_and_restored() -> Result<(), String> {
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
        state.decks_ui.search = rune::TextEdit::new("deck needle");
        state.browse.search = rune::TextEdit::new("card needle");
        state.browse.selected = Some(deck);
        state.browse.expanded.insert("group".into());
        state.settings.preset_id = Some(42);
        state.nav.set_expanded_width(Some(222.0));
        state.add.restore_draft(&ranki_model::AddCardUi {
            deck: Some(deck),
            model_index: 1,
            fields: vec![String::from("front")],
            tags: String::from("tag"),
            deck_filter: String::from("filter"),
            tag_chips: vec![String::from("chip")],
            color_hex: String::from("#fff"),
        });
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
    assert_eq!(snapshot.ui_state.theme, Some(ThemeChoice::Light));
    assert_eq!(
        snapshot.ui_state.motion,
        Some(ranki_model::MotionChoice::Reduce)
    );
    assert_eq!(snapshot.ui_state.sync_auto, Some(false));
    assert_eq!(snapshot.ui_state.deck_query, "deck needle");
    assert_eq!(snapshot.ui_state.browse_query, "card needle");
    assert_eq!(snapshot.ui_state.browse_selected, Some(deck));
    assert_eq!(snapshot.ui_state.browse_expanded, ["group"]);
    assert_eq!(snapshot.ui_state.study_preset, Some(42));
    assert_eq!(snapshot.ui_state.nav_expanded_width, Some(222.0));
    assert_eq!(snapshot.ui_state.add_card.fields, ["front"]);

    f.rt.frame(STEP);
    assert_eq!(
        writes.lock().map_err(|error| error.to_string())?.len(),
        1,
        "an unchanged frame does not write again"
    );

    let (dir, store, _, _) = create_collection(0)?;
    let mut config = ranki_model::Config::default();
    snapshot.ui_state.apply_to_config(&mut config);
    let mut options =
        ranki_model::Settings::resolve(&config, snapshot.paths.clone());
    options.ui_state = snapshot.ui_state.clone();
    let mut restored = State::launch(Launch {
        store: Box::new(store),
        options,
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
    });
    assert_eq!(restored.options.theme, ThemeChoice::Light);
    assert_eq!(restored.options.reduce_motion, Some(true));
    assert!(!restored.options.sync.auto);
    assert_eq!(restored.decks_ui.search.text, "deck needle");
    assert_eq!(restored.browse.search.text, "card needle");
    assert_eq!(restored.browse.selected, Some(deck));
    assert!(restored.browse.expanded.contains("group"));
    assert_eq!(restored.settings.preset_id, Some(42));
    assert_eq!(restored.nav.expanded_width(), Some(222.0));
    assert_eq!(restored.add.draft().fields, ["front"]);
    add_card::refresh(&mut restored);
    assert_eq!(restored.add.draft().model_index, 1);
    drop(dir);
    Ok(())
}
