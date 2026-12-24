use crate::pointer;
use std::sync::Arc;

use ranki_motion::animations as motion;
use rune::{Cx, El, col, row};
use rune_kit as kit;

use super::{State, View, start_startup_load};
use crate::theme::Pad;
use crate::theme::Space;
use crate::{
    add_card, browse, components, components::tip_layer, deck_options, decks,
    exam, filtered_deck, nav, note_types, review, screen_awake, settings,
    sound, statistics, study_ahead, sync, tags, theme,
};

pub fn setup(state: &mut State, waker: rune::Waker) {
    state.sound = sound::Player::open();
    start_startup_load(state, Arc::clone(&waker));
    state.images = Some(rune::ImageCache::new(Arc::clone(&waker)));
    state.wake = Some(waker);
}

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

pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    screen_awake::set_keep_screen_awake(state.studying());
    pointer::set_hovers(!cx.hover_none());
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
    pointer::set_animations(animations);
    cx.press_cursor(rune::Cursor::Pointer);
    let colors = state.colors();
    cx.help_look(components::tooltip_look(colors, state.theme()));
    let screen = match state.view {
        View::Decks => decks::render(&state.decks_ui, state, cx),
        View::Browse => browse::view(&state.browse, state, cx),
        View::Review => review::render(state, cx),
        View::AddCard => add_card::view(state),
        View::Settings => settings::render(state, cx),
        View::Statistics => statistics::view(&state.statistics, state, cx),
        View::NoteTypes => note_types::render(&state.note_types, state, cx),
        View::Tags => tags::render(&state.tags, state, cx),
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
    let body = if state.view == View::Review {
        col().w_full().child(screen_shell)
    } else if theme::is_mobile_width(state.width) {
        col()
            .w_full()
            .child(screen_shell)
            .child(nav::bottom_bar(state, cx))
    } else {
        railed(state, cx, screen_shell)
    };
    let keyboard = cx.keyboard_inset();
    let mut layer: Vec<El> = overlays(state, cx)
        .into_iter()
        .map(|overlay| in_band(overlay, keyboard, animations))
        .collect();
    layer.push(tip_layer());
    let [system_top, _, _, _] = cx.safe_area();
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

fn railed(state: &State, cx: &Cx<State>, screen: El) -> El {
    let body = row()
        .w_full()
        .child(nav::rail(&state.nav, state, cx))
        .child(screen);
    if state.nav.moving() {
        body.motion(rune::Spring::NONE)
    } else {
        body
    }
}

fn in_band(held: El, keyboard: f32, animations: bool) -> El {
    let band = col()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(keyboard))
        .motion(rune::Spring::NONE)
        .instant_changes()
        .child(held);
    at_once(motion().overlay.apply(band, animations), animations)
}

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

fn overlays(state: &State, cx: &mut Cx<State>) -> Vec<El> {
    let mut layer = Vec::new();
    let kit = state.kit();
    if state.view == View::Decks {
        decks::menu_overlay(state, &kit, &mut layer);
        decks::dialogs_overlay(state, &kit, &mut layer);
    }
    if state.view == View::Browse {
        browse::overlays(&state.browse, state, &mut layer);
    }
    if state.view == View::AddCard {
        add_card::overlays(state, cx, &mut layer);
    }
    if state.view == View::NoteTypes {
        note_types::overlays(&state.note_types, state, &mut layer);
    }
    if state.view == View::Tags {
        tags::overlays(&state.tags, state, &mut layer);
    }
    nav::overlays(state, cx, &mut layer);
    filtered_deck::dialog(state, cx, &mut layer);
    deck_options::dialog(state, cx, &mut layer);
    study_ahead::overlays(state, cx, &mut layer);
    exam::dialog(state, cx, &mut layer);
    if !state.toasts.entries().is_empty() {
        layer.push(nav::toasts(state, cx));
    }
    sync::State::overlays(state, cx, &mut layer);
    if let Some(cover) = system_bar_cover(state, cx.safe_area()[0]) {
        layer.push(cover);
    }
    layer
}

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
