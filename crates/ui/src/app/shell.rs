//! The app shell: the visible screen's frame, its overlays, and setup.

use std::sync::Arc;

use ranki_motion::animations as motion;
use rune::{Cx, El, col, row};
use rune_kit as kit;

use super::{State, View, start_startup_load};
use crate::theme::Pad;
use crate::theme::Space;
use crate::{
    components, components::tip_layer, deck_options, exam, filtered_deck, nav,
    sound, study_ahead, theme,
};

/// Sets up the state that needs the app's waker and its process.
pub fn setup(state: &mut State, waker: rune::Waker) {
    state.sound = sound::Player::open();
    // The window is up: now the collection can answer.
    start_startup_load(state, Arc::clone(&waker));
    state.images = Some(rune::ImageCache::new(Arc::clone(&waker)));
    state.wake = Some(waker);
}

/// The app's view: the shell around the visible screen.
pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    // A finger presses but never hovers, so controls paint no hover look and
    // open no tooltip under the pointer while it is the primary pointer.
    components::pointer::set_hovers(!cx.hover_none());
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
    layer.push(tip_layer());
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
                .on_layout_tx(|s: &mut State, [_x, _y, width, height], _tx| {
                    s.width = width;
                    s.height = height;
                })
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
        state.decks_ui.overlays(state, cx, &mut layer, &kit);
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

#[cfg(test)]
mod tests {
    use super::view;
    use crate::{
        add_card,
        app::{Launch, State, UiAction, View, dispatch},
        theme::{NAV_WIDTH, NAV_WIDTH_MIN},
        ui_tests::field_editor,
    };
    use ranki_model::{NewNote, StockModelKind, Store};
    use std::sync::{Arc, Mutex};

    fn launch(store: Box<dyn Store>) -> Launch {
        Launch {
            store,
            options: crate::Options::default(),
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
            shared_update: None,
        }
    }

    fn seeded() -> (tempfile::TempDir, State) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("collection.anki2");
        let mut store =
            ranki_storage::Collection::create(&path).expect("create");
        let model = store.ensure_model(StockModelKind::Basic).expect("model");
        let deck = store.create_deck("Seeded").expect("deck");
        let note = NewNote {
            model_id: model.id,
            deck_id: deck.id,
            fields: vec!["Question?".to_owned(), "Answer!".to_owned()],
            tags: Vec::new(),
        };
        store.add_note(&note).expect("note");
        let state = State::launch(launch(Box::new(store)));
        (dir, state)
    }

    #[test]
    fn the_shell_draws_the_decks_screen_with_its_seeded_deck() {
        let (_dir, state) = seeded();
        assert_eq!(state.decks.len(), 1);
        let mut rt = rune::Runtime::new(
            state,
            view,
            (1280.0, 800.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(rt.find("root").is_some(), "the shell is mounted");
        assert_eq!(rt.state.view, View::Decks);
    }

    #[cfg(feature = "frame-hud")]
    #[test]
    fn the_frame_hud_floats_in_the_top_right() {
        let (_dir, mut state) = seeded();
        state.hud = super::super::Hud::default();
        state.hud.set_line("144 Hz  144 fps");
        let mut rt = shell(state);
        rt.frame(0.0);
        let hud = rt.find("frame-hud").expect("the HUD is mounted");
        assert!(hud.0 > 640.0, "it sits in the right half: {hud:?}");
        assert!(hud.1 < 40.0, "it sits at the top: {hud:?}");
    }

    #[test]
    fn opening_browse_switches_the_screen_and_keeps_the_collection() {
        let (_dir, state) = seeded();
        let mut rt = rune::Runtime::new(
            state,
            view,
            (1280.0, 800.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.update(|state, tx| {
            dispatch(state, UiAction::OpenBrowse, tx);
        });
        rt.frame(0.0);
        assert_eq!(rt.state.view, View::Browse);
        assert_eq!(rt.state.decks.len(), 1);
    }

    #[test]
    fn a_tooltip_waits_for_the_rest_then_hides_at_once() {
        let (_dir, state) = seeded();
        let mut rt = shell(state);
        rt.frame(0.0);
        let divider = rt.find("nav-divider").expect("resize divider");
        rt.pointer_move(divider.0, divider.1);
        advance(&mut rt, 0.2);
        assert!(rt.help_tooltip().is_none(), "no tooltip during the wait");
        advance(&mut rt, 0.1);
        let (text, rect) = rt.help_tooltip().expect("tooltip after 250ms");
        let tip = text.to_owned();
        assert!(
            rect[1] > divider.1 && rect[1] - divider.1 < 20.0,
            "the tooltip sits just below the cursor: {rect:?} at {divider:?}"
        );
        assert!(
            (rect[0] + rect[2] * 0.5 - divider.0).abs() < 4.0,
            "the tooltip is centred on the cursor: {rect:?} at {divider:?}"
        );
        let rows: Vec<&str> = tip.lines().collect();
        assert_eq!(rows, ["Collapse", "Drag to resize"], "{tip:?}");

        rt.pointer_move(800.0, 400.0);
        rt.frame(0.0);
        assert!(rt.help_tooltip().is_none(), "the tooltip hides at once");
    }

    fn advance(rt: &mut rune::Runtime<State>, seconds: f64) {
        let step = 1.0 / 60.0;
        let mut left = seconds;
        while left > 0.0 {
            let dt = left.min(step);
            rt.frame(dt);
            left -= dt;
        }
    }

    #[test]
    fn formatting_buttons_explain_their_marks() {
        let (_dir, mut state) = seeded();
        state.view = View::AddCard;
        add_card::refresh(&mut state);
        let mut rt = shell(state);
        rt.frame(0.0);
        let help: Vec<_> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.help)
            .collect();
        assert!(help.iter().any(|text| text == "Bold"), "{help:?}");
        assert!(help.iter().any(|text| text == "Italic"), "{help:?}");
        assert!(!help.iter().any(|text| text == "B"), "{help:?}");
    }

    fn rail_element(
        rt: &rune::Runtime<State>,
        key: &str,
    ) -> ([f32; 4], f32, bool) {
        let element = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"));
        (element.rect, element.opacity, element.inert)
    }
    fn has_a11y_key(rt: &rune::Runtime<State>, key: &str) -> bool {
        rt.accessibility_tree()
            .nodes
            .iter()
            .any(|(_, node)| node.author_id() == Some(key))
    }
    fn rail_width(rt: &rune::Runtime<State>) -> f32 {
        rail_element(rt, "nav-rail").0[2]
    }
    fn glyph(rt: &rune::Runtime<State>, key: &str) -> f32 {
        let [x, _, w, _] = rail_element(rt, key).0;
        x + w * 0.5
    }
    fn click_divider(rt: &mut rune::Runtime<State>) {
        let (x, y) = rt.find("nav-divider").expect("nav divider");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }

    #[test]
    fn the_rail_rests_at_an_icon_only_width_or_a_full_one() {
        let (_dir, mut state) = seeded();
        state.options.reduce_motion = Some(true);
        state.options.ui_state.nav_width = Some(NAV_WIDTH);
        let mut rt = shell(state);
        rt.frame(0.0);

        let (icon, _, _) = rail_element(&rt, "nav-icon-Decks");
        let (_, opacity, inert) = rail_element(&rt, "nav-add-label");
        assert_eq!(opacity, 1.0);
        assert!(!inert);
        assert!(has_a11y_key(&rt, "nav-wordmark"));

        click_divider(&mut rt);
        rt.frame(0.0);
        assert_eq!(rail_width(&rt), NAV_WIDTH_MIN);
        assert_eq!(rt.state.options.ui_state.nav_width, Some(NAV_WIDTH_MIN));
        let (_, opacity, inert) = rail_element(&rt, "nav-add-label");
        assert_eq!(opacity, 0.0);
        assert!(inert);
        assert!(rail_element(&rt, "nav-add-keycap").2);
        assert!(!has_a11y_key(&rt, "nav-wordmark"));
        for key in ["nav-add", "nav-Decks", "nav-Browse"] {
            assert!(has_a11y_key(&rt, key), "compact rail keeps {key}");
        }
        let mark_help = rt
            .accessibility_tree()
            .nodes
            .iter()
            .find(|(_, node)| node.author_id() == Some("nav-mark"))
            .and_then(|(_, node)| node.label())
            .map(str::to_owned);
        assert_eq!(mark_help.as_deref(), Some("Ranki"));
        assert_eq!(glyph(&rt, "nav-icon-Decks"), NAV_WIDTH_MIN * 0.5);
        assert_eq!(glyph(&rt, "nav-mark"), NAV_WIDTH_MIN * 0.5);

        click_divider(&mut rt);
        rt.frame(0.0);
        assert_eq!(rail_width(&rt), NAV_WIDTH);
        assert_eq!(rt.state.options.ui_state.nav_width, Some(NAV_WIDTH));
        let (_, opacity, inert) = rail_element(&rt, "nav-add-label");
        assert_eq!(opacity, 1.0);
        assert!(!inert);
        assert!(has_a11y_key(&rt, "nav-wordmark"));
        assert_eq!(glyph(&rt, "nav-icon-Decks"), icon[0] + icon[2] * 0.5);
    }

    fn shell(state: State) -> rune::Runtime<State> {
        rune::Runtime::new(
            state,
            view,
            (1280.0, 800.0),
            rune::Env::new(true, 1.0),
        )
    }

    /// A phone-shaped window: the soft keyboard's own tests need a real
    /// mobile layout.
    const PHONE: (f32, f32) = (390.0, 844.0);
    /// A typical phone keyboard, in points.
    const KEYBOARD: f32 = 320.0;
    /// The height a phone keeps clear of the keyboard.
    fn band() -> f32 {
        PHONE.1 - KEYBOARD
    }

    fn phone(state: State) -> rune::Runtime<State> {
        let mut rt =
            rune::Runtime::new(state, view, PHONE, rune::Env::new(true, 1.0));
        // The first frame still reads the width the window launched with, so
        // the phone shell only appears on the next one.
        advance(&mut rt, 0.4);
        rt
    }

    /// The live element keyed `key`: the frame before still lists the elements
    /// it left behind, flagged as exiting.
    fn element(rt: &rune::Runtime<State>, key: &str) -> rune::ElementInfo {
        rt.elements()
            .into_iter()
            .find(|element| {
                element.key.as_deref() == Some(key) && !element.exiting
            })
            .unwrap_or_else(|| panic!("missing {key}"))
    }

    fn rect(rt: &rune::Runtime<State>, key: &str) -> [f32; 4] {
        element(rt, key).rect
    }

    /// The bottom edge of the live element keyed `key`.
    fn bottom(rt: &rune::Runtime<State>, key: &str) -> f32 {
        let rect = rect(rt, key);
        rect[1] + rect[3]
    }

    /// Brings a keyboard up and lets the frames that follow lay out inside the
    /// band it leaves.
    fn raise_keyboard(rt: &mut rune::Runtime<State>) {
        rt.set_keyboard_inset(KEYBOARD);
        advance(rt, 0.4);
    }

    #[test]
    fn the_tab_bar_clears_the_soft_keyboard() {
        let (_dir, state) = seeded();
        let mut rt = phone(state);
        assert!((bottom(&rt, "mobile-nav") - PHONE.1).abs() < 1.0);

        raise_keyboard(&mut rt);
        assert!(
            bottom(&rt, "mobile-nav") <= band() + 0.5,
            "the bar rose above the keyboard: {:?}",
            rect(&rt, "mobile-nav")
        );
        assert!(
            (rt.state.height - PHONE.1).abs() < 0.5,
            "the window kept its size: {}",
            rt.state.height
        );
    }

    #[test]
    fn a_focused_field_scrolls_above_the_soft_keyboard() {
        let (_dir, mut state) = seeded();
        state.view = View::AddCard;
        add_card::refresh(&mut state);
        let mut rt = phone(state);
        assert!(bottom(&rt, "add-field-0") > band(), "the field starts low");
        // The box opens with its toolbar, so the tap goes to the text under it.
        let editor =
            field_editor(&rt, "add-field-0").expect("the field's editor");
        let (x, y) =
            (editor.rect[0] + editor.rect[2] * 0.5, editor.rect[1] + 10.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.05);

        raise_keyboard(&mut rt);
        let focused = rt
            .elements()
            .into_iter()
            .find(|element| element.focused && !element.exiting)
            .expect("the field keeps focus");
        let caret = focused.caret.expect("the field draws a caret");
        assert!(
            caret[1] + caret[3] <= band() + 0.5,
            "the caret scrolled above the keyboard: {caret:?}"
        );
        let field = element(&rt, "add-field-0");
        assert!(
            field.visible[1] < band(),
            "the field shows above the keyboard: {:?}",
            field.visible
        );
    }
}
