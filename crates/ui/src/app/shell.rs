//! The app shell: the visible screen's frame, its overlays, and setup.

use std::sync::Arc;

use ranki_motion::animations as motion;
use rune::{Cx, El, col, row};
use rune_kit as kit;

use super::{State, View, start_startup_load};
use crate::theme::Pad;
use crate::theme::Space;
use crate::{
    components, components::tip_layer, deck_options, decks, exam,
    filtered_deck, nav, sound, study_ahead, theme,
};

/// Sets up the state that needs the app's waker and its process.
pub fn setup(state: &mut State, waker: rune::Waker) {
    state.sound = sound::Player::open();
    // The window is up: now the collection can answer.
    start_startup_load(state, Arc::clone(&waker));
    state.images = Some(rune::ImageCache::new(Arc::clone(&waker)));
    state.wake = Some(waker);
}

/// Records the reported root size. An unchanged report must not buy
/// another commit: the layout action alone would re-render the shell.
fn track_size(
    s: &mut State,
    [_x, _y, width, height]: [f32; 4],
    tx: &mut rune::Tx,
) {
    if s.width.to_bits() == width.to_bits()
        && s.height.to_bits() == height.to_bits()
    {
        tx.live_only();
    } else {
        s.width = width;
        s.height = height;
    }
}

/// The app's view: the shell around the visible screen.
pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    // A finger presses but never hovers, so controls paint no hover look and
    // open no tooltip under the pointer while it is the primary pointer.
    components::pointer::set_hovers(!cx.hover_none());
    components::pointer::set_touch_ui(theme::is_mobile_width(state.width));
    // The first frame draws the desktop's appearance as it is. After that, poll
    // takes a switch so every colour lands on one frame, and this frame asks
    // for the one that draws it.
    let reported = cx.system_dark();
    if state.reported_dark.get().is_none() {
        state.system_dark.set(reported);
    } else if reported != state.system_dark.get() {
        state.request_frame();
    }
    state.reported_dark.set(Some(reported));
    state.system_reduced_motion.set(cx.system_reduced_motion());
    let animations = state.animations();
    cx.reduced_motion(!animations);
    components::pointer::set_animations(animations);
    // A press target shows the hand. A field's frame, value and unit keep their
    // own cursors, and the step buttons inside the field get the hand.
    cx.press_cursor(rune::Cursor::Pointer);
    let colors = state.colors();
    cx.help_look(components::tooltip_look(colors, state.theme()));
    let screen = match state.view {
        View::Decks => state.decks_ui.view(state, cx),
        View::Browse => state.browse.view(state, cx),
        View::Review => state.review.view(state, cx),
        View::AddCard => state.add.view(state),
        View::Settings => state.settings.view(state, cx),
        View::Statistics => state.statistics.view(state, cx),
        View::NoteTypes => state.note_types.view(state, cx),
        View::Tags => state.tags.view(state, cx),
    };
    let screen_shell =
        if theme::is_mobile_width(state.width) && state.view != View::Review {
            wheel_scrolls_page(
                col().grow(1.0).min_h(0.0).min_w(0.0).child(screen),
                state.view,
            )
        } else {
            wheel_scrolls_page(el_grow(screen), state.view)
        };
    // Study draws full width: no rail and no tab bar. The screens fill the
    // window behind themselves, so the body leaves its own surface to the root
    // rather than painting a second full-window rectangle every frame.
    let body = if state.view == View::Review {
        col().w_full().child(screen_shell)
    } else if theme::is_mobile_width(state.width) {
        col()
            .w_full()
            .child(screen_shell)
            .child(state.nav.bottom_bar(state, cx))
    } else {
        railed(state, cx, screen_shell)
    };
    // The soft keyboard covers the bottom of the window without resizing it,
    // so the shell keeps to the band above it: every screen reflows there, and
    // the layouts that read `root` (the study stage, the dialogs) size
    // themselves against it too.
    let keyboard = cx.keyboard_inset();
    let mut layer: Vec<El> = overlays(state, cx)
        .into_iter()
        .map(|overlay| in_band(overlay, keyboard, animations))
        .collect();
    // Last, so the pointer's tooltip paints over every screen and dialog.
    layer.push(tip_layer::<State>(
        theme::Style::new(colors, state.theme()),
        state.width,
        state.height - keyboard,
    ));
    // The status bar is not the app's to draw on: the shell gives up that strip
    // to the system and keeps the screens and their height math below it.
    let [system_top, _, _, _] = cx.safe_area();
    // Above every overlay, and outside the keyboard band: the frame-time readout
    // measures the window, so nothing the shell does may move it.
    #[cfg(feature = "frame-hud")]
    let hud_layer = layer.into_iter().chain(state.hud.view(colors, system_top));
    #[cfg(feature = "frame-hud")]
    let layer: Vec<El> = hud_layer.collect();
    kit::root(
        at_once(
            col()
                .w_full()
                .h_full()
                .fill(colors.base)
                .on_layout_tx(track_size)
                .pad_t(Space::nearest(system_top))
                .child(
                    // The margin takes the covered height out of the free
                    // space layout hands the shell, so a screen reflows in the
                    // same frame the inset changes. No spring: the band tracks
                    // the window and the keyboard exactly.
                    body.key("root")
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .margin_b(Space::nearest(keyboard))
                        .motion(rune::Spring::NONE),
                ),
            animations,
        ),
        layer,
    )
}

/// The desktop shell: the rail and the screen beside it.
///
/// A moving rail steps its width every frame, so the page lands where it is
/// put rather than springing after the rail's edge.
fn railed(state: &State, cx: &Cx<State>, screen: El) -> El {
    let body = row()
        .w_full()
        .child(state.nav.rail(state, cx))
        .child(screen);
    if state.nav.moving() {
        body.motion(rune::Spring::NONE)
    } else {
        body
    }
}

/// Holds one overlay in the band the soft keyboard leaves, so a dialog centers
/// above the keyboard instead of under it, and a bottom-pinned toast rides on
/// top of the band.
///
/// The overlay lands fully drawn on the frame it opens and is gone on the frame
/// it closes: a menu is there to read, not to grow in, and not to linger over
/// what the press that dismissed it revealed.
fn in_band(held: El, keyboard: f32, animations: bool) -> El {
    let band = col()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(keyboard))
        .motion(rune::Spring::NONE)
        // Lands every change inside the overlay, so the dim, the surface and
        // the rows that mount with it arrive together. Rune gives each of them
        // a default entrance fade of its own otherwise, and the pieces land on
        // different frames: a popup that flickers while it opens.
        .instant_changes()
        .child(held);
    at_once(motion().overlay.apply(band, animations), animations)
}

/// Lands every change inside `el` at once when animations are off: layout,
/// opacity, transforms, the elements it gains or loses, its presence, and the
/// pointer's own hover tracks.
fn at_once(el: El, animations: bool) -> El {
    let hover = motion().hover;
    if animations {
        el.hover_motion_within(hover.enter, hover.exit)
    } else {
        el.hover_motion_within(rune::Anim::INSTANT, rune::Anim::INSTANT)
            .instant_changes()
            .motion(rune::Spring::NONE)
            .transition(rune::Transition::none())
    }
}

fn wheel_scrolls_page(shell: El, view: View) -> El {
    // The no-op handler makes the full-width shell a wheel hit; returning false
    // leaves the wheel to the viewport named below.
    let scroller = match view {
        View::Decks => "decks-scroll",
        View::Browse => "browse-table",
        View::Review => "review-stage-scroll",
        View::AddCard => "add-scroll",
        View::Settings => "settings-scroll",
        View::Statistics => "statistics-scroll",
        View::NoteTypes => "note-types-scroll",
        View::Tags => "tags-scroll",
    };
    shell.on_wheel_any(|_, _| false).wheel_scrolls(scroller)
}

fn el_grow(child: El) -> El {
    col().grow(1.0).min_w(0.0).h_full().child(child)
}

/// Dialogs, the help sheet, and the toast, drawn above the shell.
fn overlays(state: &State, cx: &mut Cx<State>) -> Vec<El> {
    let mut layer = Vec::new();
    let kit = state.kit();
    // Per-screen overlays draw only on their own screen, even if a
    // transient menu somehow survives navigation.
    if state.view == View::Decks {
        decks::menu_overlay(state, &kit, &mut layer);
        decks::dialogs_overlay(state, &kit, &mut layer);
    }
    if state.view == View::Browse {
        state.browse.overlays(state, cx, &mut layer, &kit);
    }
    if state.view == View::AddCard {
        state.add.overlays(state, cx, &mut layer, &kit);
    }
    if state.view == View::NoteTypes {
        state.note_types.overlays(state, &mut layer, &kit);
    }
    if state.view == View::Tags {
        state.tags.overlays(state, &mut layer, &kit);
    }
    state.sync.overlays(state, cx, &mut layer);
    nav::overlays(state, cx, &mut layer);
    filtered_deck::dialog(state, cx, &mut layer);
    if let Some(dialog) = deck_options::dialog(state, cx) {
        layer.push(dialog);
    }
    study_ahead::overlays(state, cx, &mut layer);
    if let Some(dialog) = exam::dialog(state, cx) {
        layer.push(dialog);
    }
    if !state.toasts.is_empty() {
        layer.push(nav::toasts(state, cx));
    }
    if let Some(cover) = system_bar_cover(state, cx.safe_area()[0]) {
        layer.push(cover);
    }
    layer
}

/// An opaque band across the status bar, above every layer, so a dialog scrim
/// or a sheet never tints the strip the clock and battery sit in.
fn system_bar_cover(state: &State, top: f32) -> Option<El> {
    (top > 0.0).then(|| {
        col()
            .key("system-bar-cover")
            .pin(Some(0.0), Some(0.0), Some(0.0), None)
            .h(top)
            .fill(state.colors().base)
            .inert()
    })
}
