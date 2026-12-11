//! The bottom-right toast stack and its countdown bars.

use crate::components::Tip;
use crate::theme::Pad;
use crate::theme::Space;
use std::time::Duration;

use ranki_motion::animations as motion;
use ranki_motion::land;
use rune::{Cursor, Cx, El, Icon, TextStyle, Tween, Tx, col, el, row, text};

use crate::{
    app::{State as AppState, TOAST_LIFETIME, Toast, ToastKind},
    components, icons, pointer,
    theme::{self, Bordered, Rounding},
};

static WARNING: Icon = Icon {
    name: "icon-warning",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10.3 3.8 2.6 17a2 2 0 0 0 1.7 3h15.4a2 2 0 0 0 1.7-3L13.7 3.8a2 2 0 0 0-3.4 0z"/><path d="M12 9v4"/><path d="M12 17h.01"/></g>"#,
};

static ERROR: Icon = Icon {
    name: "icon-error",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M9 9l6 6M15 9l-6 6"/></g>"#,
};

pub fn toasts(state: &AppState, _cx: &mut Cx<AppState>) -> El {
    let animations = state.animations();
    let spring = land(motion().settle, animations);
    let layout = ToastLayout::new(state);
    let held = state.held_toasts();
    prune_countdowns(state, held);
    let cards = state.toasts.iter().enumerate().map(|(index, toast)| {
        toast_card(state, toast, index, held, &layout, animations, spring)
    });
    let mut stack = el()
        .key("toast-stack")
        .pin(None, None, Some(16.0), Some(layout.bottom))
        .w(layout.width)
        .h(layout.height)
        .motion(spring);
    // The shell lands an overlay's contents at once. A toast is the one overlay
    // whose arrival is the point, so with animations on its cards keep their
    // rise and fade. With them off the stack lands whole like every other.
    if animations {
        stack = stack.animated_changes();
    }
    stack
        .on_hover_change(|state: &mut AppState, inside, _tx: &mut Tx| {
            state.toast_stack_expanded = inside;
        })
        .children(cards)
}

/// Measured positions of the collapsed or expanded cards.
struct ToastLayout {
    width: f32,
    bottom: f32,
    height: f32,
    offsets: Vec<f32>,
    widths: Vec<f32>,
}

impl ToastLayout {
    #[expect(
        clippy::excessive_nesting,
        reason = "collapsed and expanded offsets are decided in one stack pass"
    )]
    fn new(state: &AppState) -> Self {
        let width = (state.width - 32.0).clamp(0.0, 320.0);
        let bottom = if theme::is_mobile_width(state.width) {
            theme::MOBILE_NAV_HEIGHT + 16.0
        } else {
            16.0
        };
        let count = state.toasts.len();
        let heights: Vec<f32> = state
            .toasts
            .iter()
            .map(|toast| toast_height(&toast.text, width))
            .collect();
        let mut offsets = vec![0.0; count];
        let mut used_height = 0.0;
        for depth in 1..count {
            let card_height = heights
                .get(count.saturating_sub(depth))
                .copied()
                .unwrap_or(0.0);
            used_height += card_height;
            let index = count.saturating_sub(depth.saturating_add(1));
            let next = index.saturating_add(1);
            let offset = if state.toast_stack_expanded {
                used_height
                    + 12.0 * f32::from(u16::try_from(depth).unwrap_or(u16::MAX))
            } else {
                let front_bottom = offsets.get(next).copied().unwrap_or(0.0)
                    + heights.get(next).copied().unwrap_or(0.0);
                let peek = (front_bottom + 12.0 - card_height).max(0.0);
                (used_height * 0.2).max(peek)
            };
            if let Some(slot) = offsets.get_mut(index) {
                *slot = offset;
            }
        }
        let width_of = |index: usize| {
            let depth = count.saturating_sub(index.saturating_add(1));
            (width - 6.0 * f32::from(u16::try_from(depth).unwrap_or(u16::MAX)))
                .max(0.0)
        };
        let widths = (0..count).map(width_of).collect();
        let height = offsets
            .iter()
            .zip(heights.iter())
            .map(|(offset, card_height)| offset + card_height)
            .fold(0.0, f32::max);
        Self {
            width,
            bottom,
            height,
            offsets,
            widths,
        }
    }
}

/// Draws one card, with its tone icon, message, and countdown. The pointer on
/// the card holds its countdown, and a press anywhere on it dismisses it.
#[expect(
    clippy::too_many_arguments,
    reason = "a card needs state, its toast, its index, the stack layout, and motion, drawn in one chain"
)]
fn toast_card(
    state: &AppState,
    toast: &Toast,
    index: usize,
    held: usize,
    layout: &ToastLayout,
    animations: bool,
    spring: rune::Spring,
) -> El {
    let colors = state.colors();
    let (hue, glyph) = match toast.kind {
        ToastKind::Success => (colors.green, &icons::CHECK),
        ToastKind::Warning => (colors.peach, &WARNING),
        ToastKind::Error => (colors.red, &ERROR),
    };
    let seq = toast.seq;
    let width = layout.widths.get(index).copied().unwrap_or(0.0);
    let offset = layout.offsets.get(index).copied().unwrap_or(0.0);
    let height = toast_height(&toast.text, layout.width);
    let left = ((toast.expires - state.clock) / TOAST_LIFETIME).clamp(0.0, 1.0);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the remaining fraction is clamped to 0..=1"
    )]
    let fraction = left as f32;
    let bar_width = width * fraction;
    // A held card shows its frozen remainder; releasing it starts the bar over
    // from that remainder, so the countdown resumes where the hover stopped it.
    let counting = animations && index >= held;
    let tween = counting.then(|| progress_tween(state, seq, bar_width, left));
    let body = pointer::land_press(
        col()
            .key(format!("toast-card-{seq}"))
            .w(width)
            .h(height)
            .rounded(Rounding::Control)
            .fill(colors.surface0)
            .hover_fill(colors.surface1)
            .press_fill(colors.surface1)
            .rim(colors.surface1)
            .clipped(Rounding::Control)
            .cursor(Cursor::Pointer)
            .role("button")
            .label(format!("Dismiss notification: {}", toast.text))
            .tip("Press to dismiss. Hover to pause the countdown.")
            .on_press_tx(move |state: &mut AppState, _tx: &mut Tx| {
                state.clear_toast_if(Some(seq));
            })
            .motion(spring)
            .transition(motion().toast.effect_at(animations))
            .transition_motion(
                motion().toast.enter_at(animations),
                motion().toast.exit_at(animations),
            )
            .child(
                row()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .items_center()
                    .gap_by(Space::RELATED)
                    .pad_x(Space::BLOCK)
                    .pad_y(Space::RELATED)
                    .child(components::icon(glyph, 20.0, hue))
                    .child(
                        text(toast.text.clone())
                            .font(TextStyle::new(13.0, 400.0).lh(18.0))
                            .color(colors.text)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    ),
            )
            .child(toast_progress(seq, width, bar_width, hue, tween.as_ref())),
    );
    let card_wrapper = el()
        .key(format!("toast-{seq}"))
        .pin(None, None, Some(0.0), Some(offset))
        .w(width);
    let settled_wrapper = if animations {
        card_wrapper
    } else {
        card_wrapper.instant_changes()
    };
    motion()
        .toast
        .fade(settled_wrapper, animations)
        .child(hold_on_hover(body, seq))
}

/// The card wrapped so resting the pointer on it holds its countdown. The
/// card's tip takes its hover callback for itself, so the hold sits here.
fn hold_on_hover(body: El, seq: u64) -> El {
    el().on_hover_change(move |state: &mut AppState, inside, tx: &mut Tx| {
        if inside {
            state.hold_toast(seq, tx.clock());
        } else {
            state.release_toast(seq, tx.clock());
        }
    })
    .child(body)
}

/// The dim track and the tone-colored countdown that drains along the card's
/// bottom edge. The card rounds and clips both, so the ends stay inside it.
#[expect(
    clippy::too_many_arguments,
    reason = "the bar needs its identity, track, fill, tone, and countdown"
)]
fn toast_progress(
    seq: u64,
    track_width: f32,
    bar_width: f32,
    hue: rune::Color,
    tween: Option<&Tween<[f32; 4]>>,
) -> El {
    let fill = el()
        .key(format!("toast-progress-{seq}"))
        .size(bar_width, 3.0)
        .fill(hue);
    let presented_fill = if let Some(live) = tween {
        fill.live_rect(live)
    } else {
        fill
    };
    el().w(track_width)
        .h(3.0)
        .fill(theme::alpha(hue, 0.18))
        .child(presented_fill)
}

/// Drops the countdown of every card that is gone or held, so a released card
/// starts its bar over from the remainder it kept.
fn prune_countdowns(state: &AppState, held: usize) {
    state.nav.progress.borrow_mut().retain(|seq, _| {
        state
            .toasts
            .iter()
            .position(|toast| toast.seq == *seq)
            .is_some_and(|index| index >= held)
    });
}

/// Keeps one countdown per counting message so the bar does not restart when
/// the stack expands or another message arrives.
#[expect(
    clippy::too_many_arguments,
    reason = "the bar needs the cache, its message, and the remainder it starts from"
)]
fn progress_tween(
    state: &AppState,
    seq: u64,
    width: f32,
    left: f64,
) -> Tween<[f32; 4]> {
    state
        .nav
        .progress
        .borrow_mut()
        .entry(seq)
        .or_insert_with(|| {
            Tween::linear(
                [0.0, 0.0, width, 3.0],
                [0.0, 0.0, 0.0, 3.0],
                Duration::from_secs_f64(left * TOAST_LIFETIME),
            )
        })
        .clone()
}

/// Estimated card height from wrapped message text. The icon, its gap, and the
/// padding leave about 260 points for text at the default width.
fn toast_height(text: &str, width: f32) -> f32 {
    let text_width = (width - 58.0).max(1.0);
    let per_line = if text_width >= 220.0 {
        40
    } else if text_width >= 160.0 {
        30
    } else {
        20
    };
    let lines = text.chars().count().div_ceil(per_line);
    let total = lines.saturating_mul(18).saturating_add(24);
    let pixels = f32::from(u16::try_from(total).unwrap_or(u16::MAX));
    pixels.max(64.0)
}
