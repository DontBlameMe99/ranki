use ranki_motion::animations as motion;
use ranki_motion::land;
use rune::text::{RichLayoutOptions, measure_with};
use rune::{
    Color, Cursor, Cx, El, Icon, Spring, TextStyle, Tx, col, el, row, text,
};
use rune_kit as kit;
use rune_kit::headless;

use crate::{
    app::{State as AppState, TOAST_LIFETIME, Toast, ToastKind, View},
    components::{self, Tip},
    icons, review,
    theme::{self, Bordered, Palette, Rounding},
};

static WARNING: Icon = Icon {
    name: "icon-warning",
    view: 24.0,
    body: r#"
<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10.3 3.8 2.6 17a2 2 0 0 0 1.7 3h15.4a2 2 0 0 0 1.7-3L13.7 3.8a2 2 0 0 0-3.4 0z"/><path d="M12 9v4"/><path d="M12 17h.01"/></g>"#,
};

static ERROR: Icon = Icon {
    name: "icon-error",
    view: 24.0,
    body: r#"
<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M9 9l6 6M15 9l-6 6"/></g>"#,
};

pub fn toasts(state: &AppState, _cx: &mut Cx<AppState>) -> El {
    let animations = state.animations();
    let spring = land(motion().settle, animations);
    let k = state.kit();
    let colors = state.colors();
    let width = (state.width - 32.0).clamp(0.0, 320.0);
    let bottom = if state.view == View::Review {
        review::toast_clearance(state) + 16.0
    } else if theme::is_mobile_width(state.width) {
        theme::MOBILE_NAV_HEIGHT + 16.0
    } else {
        16.0
    };
    let height_of = |id: u64| {
        state
            .toasts
            .entries()
            .iter()
            .find(|entry| entry.id == id)
            .map_or(0.0, |entry| toast_height(&entry.options.text, width, &k))
    };
    let expanded = state.toasts.stack().expanded();
    let mut height: f32 = 0.0;
    let mut cards = Vec::new();
    for entry in state.toasts.entries() {
        let Some(place) = state.toasts.place(entry.id, height_of) else {
            continue;
        };
        if !place.visible && !expanded {
            continue;
        }
        height = height.max(place.lift + place.height);
        cards.push(toast_card(&ToastCard {
            state,
            k: &k,
            colors: &colors,
            entry,
            place,
            width,
            animations,
            spring,
        }));
    }
    let mut stack = el()
        .key("toast-stack")
        .pin(None, None, Some(16.0), Some(bottom))
        .w(width)
        .h(height)
        .motion(spring)
        .on_hover_change(|s: &mut AppState, inside, tx: &mut Tx| {
            s.set_toast_pointer_inside(inside);
            let now = tx.clock();
            let event = if inside {
                kit::ToastEvent::PointerOver { now }
            } else {
                kit::ToastEvent::PointerLeft { now }
            };
            s.toast_event(event, tx);
        });
    if animations {
        stack = stack.animated_changes();
    }
    stack.children(cards)
}

struct ToastCard<'a, 'b> {
    state: &'a AppState,
    k: &'b kit::Kit,
    colors: &'b Palette,
    entry: &'b kit::ToastEntry<Toast>,
    place: kit::ToastPlacement,
    width: f32,
    animations: bool,
    spring: Spring,
}

fn toast_card(spec: &ToastCard<'_, '_>) -> El {
    let k = spec.k;
    let colors = spec.colors;
    let entry = spec.entry;
    let place = spec.place;
    let width = spec.width;
    let animations = spec.animations;
    let spring = spec.spring;
    let (hue, glyph) = match entry.options.kind {
        ToastKind::Success => (colors.green, &icons::CHECK),
        ToastKind::Warning => (colors.peach, &WARNING),
        ToastKind::Error => (colors.red, &ERROR),
    };
    let id = entry.id;
    let dismiss = move |s: &mut AppState, tx: &mut Tx| {
        let now = tx.clock();
        s.toast_event(kit::ToastEvent::Dismissed { id: Some(id), now }, tx);
    };
    let body = if place.content {
        let role = if entry.options.kind == ToastKind::Error {
            "alert"
        } else {
            "status"
        };
        let surface = toast_surface(spec, hue, glyph);
        headless::Toast::new(entry.key.clone())
            .role(role)
            .content(surface)
            .build()
            .h(place.height)
            .motion(spring)
            .transition(motion().toast.effect_at(animations))
            .transition_motion(
                motion().toast.enter_at(animations),
                motion().toast.exit_at(animations),
            )
            .label(format!("Dismiss notification: {}", entry.options.text))
            .tip("Press to dismiss. Hover to pause the countdown.")
            .on_press_tx(dismiss)
    } else {
        k.elevate(
            el().w(width)
                .h(place.height)
                .rounded(Rounding::Chip)
                .fill(k.c.layer_01),
            &k.elevation.floating,
        )
        .role("button")
        .label(format!("Dismiss notification: {}", entry.options.text))
        .tip("Press to dismiss. Hover to pause the countdown.")
        .on_press_tx(dismiss)
    };
    let wrapper = el()
        .key(format!("toast-{id}"))
        .pin(None, None, Some(0.0), Some(place.lift))
        .w(width)
        .h(place.height)
        .origin(0.5, 0.0)
        .scale(place.scale)
        .motion(spring)
        .cursor(Cursor::Pointer)
        .child(body);
    let settled = if animations {
        wrapper
    } else {
        wrapper.instant_changes()
    };
    motion().toast.fade(settled, animations)
}

fn toast_surface(
    spec: &ToastCard<'_, '_>,
    hue: Color,
    glyph: &'static Icon,
) -> El {
    let state = spec.state;
    let k = spec.k;
    let entry = spec.entry;
    let width = spec.width;
    let title = text(entry.options.text.clone())
        .key("title")
        .font(TextStyle {
            line_height: k.text_size(20.0),
            ..k.ty.ui_medium
        })
        .color(k.c.text_base)
        .wrap_anywhere()
        .w_full();
    let top = row()
        .key("top")
        .w_full()
        .gap(12.0)
        .items_start()
        .child(
            el().key("icon")
                .size(k.text_size(16.0), k.text_size(20.0))
                .center()
                .a11y_hidden()
                .child(components::icon(glyph, 16.0, hue)),
        )
        .child(
            col()
                .key("content")
                .grow(1.0)
                .shrink()
                .a11y_hidden()
                .child(title),
        );
    let mut surface = k.elevate(
        col()
            .w(width)
            .padding(12.0)
            .gap(12.0)
            .radius(Rounding::Chip.px())
            .fill(k.c.layer_01)
            .child(top),
        &k.elevation.floating,
    );
    if let Some(fraction) =
        kit::Toast::countdown_fraction(entry.timer, TOAST_LIFETIME, state.clock)
    {
        let track = row()
            .key("progress")
            .pin(Some(0.0), None, Some(0.0), Some(0.0))
            .h(3.0)
            .fill(k.c.surface_base)
            .a11y_hidden()
            .child(
                el().key("progress-fill")
                    .h_full()
                    .w_frac(fraction)
                    .fill(hue)
                    .a11y_hidden(),
            );
        let clip = el()
            .key("progress-clip")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .clip_rounded(Rounding::Chip.px())
            .a11y_hidden()
            .child(track);
        surface = surface.child(clip);
    }
    surface
}

fn toast_height(text: &str, width: f32, k: &kit::Kit) -> f32 {
    let text_width = (width - 52.0).max(1.0);
    let style = TextStyle {
        line_height: k.text_size(20.0),
        ..k.ty.ui_medium
    };
    let (_, text_height) = measure_with(
        text,
        &[],
        style,
        Some(text_width),
        RichLayoutOptions::new().wrap_anywhere(),
    );
    text_height.max(k.text_size(20.0)) + 24.0
}
