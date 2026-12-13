use std::fs;
use std::sync::{Arc, Mutex};

use crate::app::{SCENES, State};
use rune::{ElementInfo, Runtime};

use super::{Launch, Options, no_save, runtime_in};

const SLACK: f32 = 0.5;

type Size = (&'static str, (f32, f32));

const OUT_OF_SCOPE: [(&str, &str); 9] = [
    ("settings", "its own scroll shell with centered cards"),
    (
        "settings-amoled",
        "the settings shell, with the AMOLED switch on",
    ),
    ("statistics", "its own scroll shell with fixed chart widths"),
    (
        "statistics-all",
        "the statistics shell, on its widest range",
    ),
    ("add", "the add-card page owns its own field column"),
    ("add-long", "the add-card page owns its own field column"),
    ("add-typst", "the add-card page owns its own field column"),
    (
        "add-typst-error",
        "the add-card page owns its own field column",
    ),
    (
        "add-occlusion",
        "the add-card page owns its own field column",
    ),
];

const SIZES: [Size; 3] = [
    ("narrow", (320.0, 568.0)),
    ("phone", (390.0, 844.0)),
    ("desktop", (1280.0, 800.0)),
];

fn state() -> Result<(tempfile::TempDir, State), String> {
    let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
    let path = dir.path().join("collection.anki2");
    let store = ranki_storage::Collection::create(&path)
        .map_err(|error| error.to_string())?;
    let media = dir.path().join("collection.media");
    fs::create_dir_all(&media).map_err(|error| error.to_string())?;
    let mut options = Options::default();
    options.paths.collection = path;
    options.paths.media_dir = media;

    let state = State::launch(Launch {
        store: Box::new(store),
        options,
        save_settings: no_save(),
        sync_at_startup: false,
        startup_sync_result: Arc::new(Mutex::new(None)),
        shared_update: None,
    });
    Ok((dir, state))
}

fn runtime_for(scene: fn(&mut State), size: (f32, f32)) -> Runtime<State> {
    let (dir, mut state) = state().expect("a collection for the scene");
    scene(&mut state);
    let mut rt = runtime_in(state, size, true);
    for at in [0.1, 0.5, 2.0] {
        rt.frame(at);
    }
    drop(dir);
    rt
}

fn escapes(child: &ElementInfo, parent: &ElementInfo) -> Option<String> {
    if parent.role == "text" {
        return None;
    }
    let [x, y, w, h] = child.rect;
    let [px, py, pw, ph] = parent.rect;
    let right = x + w;
    let bottom = y + h;
    let sideways =
        !parent.scroll_axes[0] && (x < px - SLACK || right > px + pw + SLACK);
    let upright =
        !parent.scroll_axes[1] && (y < py - SLACK || bottom > py + ph + SLACK);
    if sideways || upright {
        return Some(format!(
            "{} ({} {:?}) at [{x:.1}, {y:.1}, {w:.1}, {h:.1}] leaves {} ({} {:?}) at \
             [{px:.1}, {py:.1}, {pw:.1}, {ph:.1}]",
            child.path,
            child.role,
            child.key,
            parent.path,
            parent.role,
            parent.key
        ));
    }
    None
}

fn overflows(elements: &[ElementInfo]) -> Vec<String> {
    let mut found = Vec::new();
    for (index, child) in elements.iter().enumerate() {
        let Some(parent) = child
            .parent
            .filter(|parent| *parent < elements.len() && *parent != index)
            .map(|parent| &elements[parent])
        else {
            continue;
        };
        if child.exiting || child.moving || (child.scale - 1.0).abs() > 0.001 {
            continue;
        }
        if let Some(report) = escapes(child, parent) {
            found.push(report);
        }
    }
    found
}

#[test]
#[expect(
    clippy::excessive_nesting,
    reason = "the guard walks the scenes, the sizes, and each box inside them"
)]
fn no_screen_draws_a_child_outside_its_parent() {
    let unknown: Vec<&str> = OUT_OF_SCOPE
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| SCENES.iter().all(|(scene, _)| scene != name))
        .collect();
    assert!(unknown.is_empty(), "no such scene: {unknown:?}");

    let mut failures = Vec::new();
    for (name, scene) in SCENES
        .iter()
        .filter(|(name, _)| OUT_OF_SCOPE.iter().all(|(skip, _)| skip != name))
    {
        for (label, size) in SIZES {
            let rt = runtime_for(*scene, size);
            let elements = rt.elements();
            for report in overflows(&elements) {
                failures
                    .push(format!("{name} at {label} {}: {report}", size.0));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} boxes leave the box that draws them:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
