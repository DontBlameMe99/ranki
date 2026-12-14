//! With animations off, changes land whole in the frame that asks for them:
//! press and hover tracks snap, a picked segment's pill is already home, and
//! a frame after any of it reports nothing still moving.

use super::{by_key, seed, start_review};
use crate::app::View;
use rune::{ElementInfo, Key, KeyEvent, Mods};

const STEP: f64 = 1.0 / 60.0;

/// Animations off from the first frame that draws them.
fn motion_off(rt: &mut super::Rt) {
    rt.update(|state, _| state.options.reduce_motion = Some(true));
    rt.frame(0.0);
    rt.frame(0.5);
}

fn goto_settings(rt: &mut super::Rt) {
    rt.update(|state, tx| state.goto(View::Settings, tx));
    rt.frame(0.0);
    rt.frame(0.5);
}

fn center(rt: &super::Rt, key: &str) -> (f32, f32) {
    let rect = by_key(rt, key).rect;
    (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5)
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "press, segment pill, and revealed answer are the reduced-motion landings"
)]
fn press_and_hover_land_at_once_with_animations_off() -> Result<(), String> {
    let mut f = seed(1, super::no_save())?;
    motion_off(&mut f.rt);
    let (x, y) = center(&f.rt, "nav-Settings");
    f.rt.pointer_move(x, y);
    f.rt.frame(STEP);
    assert_eq!(
        by_key(&f.rt, "nav-Settings").hover,
        1.0,
        "hover is on at once"
    );
    f.rt.pointer_move(5.0, 5.0);
    f.rt.frame(STEP);
    assert_eq!(
        by_key(&f.rt, "nav-Settings").hover,
        0.0,
        "hover is off at once"
    );
    f.rt.pointer_move(x, y);
    f.rt.pointer_down(x, y);
    f.rt.frame(STEP);
    assert_eq!(
        by_key(&f.rt, "nav-Settings").press,
        1.0,
        "press is on at once"
    );
    f.rt.pointer_up(x, y);
    f.rt.frame(STEP);
    // The press also switches the view, whose instant commit settles the flip on
    // the next frame. A fade would still be running here.
    assert!(
        !f.rt.frame(STEP),
        "nothing still moves once the press lands"
    );
    assert_eq!(
        by_key(&f.rt, "nav-Settings").press,
        0.0,
        "press is off at once"
    );
    // A picked segment's pill is already home.
    let mut f = seed(1, super::no_save())?;
    motion_off(&mut f.rt);
    goto_settings(&mut f.rt);
    let track = by_key(&f.rt, "appearance-theme");
    let indicator = |rt: &super::Rt| -> ElementInfo {
        rt.elements()
            .into_iter()
            .find(|e| {
                e.key.as_deref() == Some("indicator")
                    && e.rect[0] >= track.rect[0]
                    && e.rect[0] + e.rect[2]
                        <= track.rect[0] + track.rect[2] + 1.0
                    && e.rect[1] >= track.rect[1]
                    && e.rect[1] + e.rect[3]
                        <= track.rect[1] + track.rect[3] + 1.0
            })
            .unwrap_or_else(|| panic!("no indicator inside the theme track"))
    };
    let segment =
        f.rt.elements()
            .into_iter()
            .find(|e| {
                e.path.contains("appearance-theme")
                    && e.key.as_deref() == Some("segment0")
            })
            .ok_or_else(|| String::from("no first theme segment"))?;
    let (x, y) = (
        segment.rect[0] + segment.rect[2] * 0.5,
        segment.rect[1] + segment.rect[3] * 0.5,
    );
    f.rt.pointer_move(x, y);
    f.rt.pointer_down(x, y);
    f.rt.frame(STEP);
    let held =
        f.rt.elements()
            .into_iter()
            .find(|e| {
                e.path.contains("appearance-theme")
                    && e.key.as_deref() == Some("segment0")
            })
            .ok_or_else(|| String::from("no first theme segment"))?;
    assert_eq!(held.press, 1.0, "segment press is on at once");
    f.rt.pointer_up(x, y);
    assert!(!f.rt.frame(STEP), "nothing still moves after the pick");
    let pill = indicator(&f.rt);
    assert_eq!(pill.rect, pill.target, "the pill is already on its segment");
    // A revealed answer is whole at once.
    let mut f = seed(2, super::no_save())?;
    motion_off(&mut f.rt);
    start_review(&mut f);
    f.rt.frame(0.5);
    f.rt.key(KeyEvent {
        key: Key::Text(" ".into()),
        mods: Mods::default(),
    });
    assert!(!f.rt.frame(STEP), "nothing still moves after the reveal");
    let answer = by_key(&f.rt, "review-answer");
    assert_eq!(answer.opacity, 1.0, "the answer is drawn whole");
    assert_eq!(answer.rect, answer.target, "the answer is already home");
    Ok(())
}
