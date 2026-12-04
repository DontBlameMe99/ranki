//! Ranki's motion vocabulary: every animation ranki-ui draws, in one list.
//!
//! Screen and component code never picks a spring. It asks [`animations`] for
//! the named behavior and hands the element to that behavior:
//!
//! ```
//! use ranki_motion::animations;
//!
//! let list = animations();
//! let row = list.fold.apply(rune::row(), true);
//! let dialog = list.overlay.apply(rune::col(), true);
//! let button = list.hover.hover(rune::row());
//! # let _ = (row, dialog, button);
//! ```
//!
//! The list below is the whole tuning surface for ranki-ui's own animations:
//! kit widgets keep the motion their `Kit` theme gives them. Change a value
//! here and every ranki-ui component that uses that behavior changes with it.
//!
//! | Behavior | What it is for |
//! |---|---|
//! | `hover` | A pointer arriving on or leaving any interactive control |
//! | `press` | A press going down and coming back up |
//! | `settle` | A small state change: a selected pill, a fill, a progress bar |
//! | `fold` | Rows moving away as a list closes |
//! | `overlay` | A dialog, menu, sheet, or popup opening and leaving |
//! | `toast` | A notification arriving and being dismissed |
//! | `stage` | The study card and its answer swapping |
//! | `attention` | A control that wants the eye, such as a recording keycap |
//! | `rejected` | A refused action, such as a key that is already taken |
//!
//! The app's animations switch (`Animations: Off` in Settings) lands every one
//! of these at once through the shell's `instant_changes`; the list still
//! describes the state an element settles into.

use rune::tok::motion;
use rune::{Anim, Curve, Easing, El, MotionIntent, Spring, Transition};

/// How long an overlay takes to leave, in seconds.
const OVERLAY_EXIT: f32 = 0.25;
/// How far a toast rises into place, in points.
const TOAST_RISE: f32 = 12.0;
/// How far a refused control nudges, in points.
const REJECTED_NUDGE: f32 = 6.0;

/// An enter and exit curve, both ways.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pair {
    pub enter: Anim,
    pub exit: Anim,
}

impl Pair {
    /// Curves a pointer arrival follows on any control in this subtree.
    #[must_use]
    pub fn hover(self, element: El) -> El {
        element.token_hover_motion(self.enter, self.exit)
    }

    /// Curves a press and its release follow on this control.
    #[must_use]
    pub fn press(self, element: El) -> El {
        element.token_press_motion(self.enter, self.exit)
    }
}

/// How an element appears and leaves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Presence {
    /// What the element looks like when it is gone.
    pub effect: Transition,
    pub enter: Anim,
    pub exit: Anim,
}

impl Presence {
    /// The effect, or none when animations are off.
    #[must_use]
    pub fn effect_at(self, animations: bool) -> Transition {
        if animations {
            self.effect
        } else {
            Transition::none()
        }
    }

    /// The enter curve, or an instant landing when animations are off.
    #[must_use]
    pub const fn enter_at(self, animations: bool) -> Anim {
        if animations {
            self.enter
        } else {
            Anim::INSTANT
        }
    }

    /// The exit curve, or an instant landing when animations are off.
    #[must_use]
    pub const fn exit_at(self, animations: bool) -> Anim {
        if animations { self.exit } else { Anim::INSTANT }
    }

    /// Applies the effect and its curves. An element that is already present
    /// only uses the exit on removal.
    #[must_use]
    pub fn apply(self, element: El, animations: bool) -> El {
        element
            .transition(self.effect_at(animations))
            .transition_motion(
                self.enter_at(animations),
                self.exit_at(animations),
            )
    }

    /// The same curves, fading only: for a wrapper whose child already carries
    /// the travel of [`Self::effect`].
    #[must_use]
    pub fn fade(self, element: El, animations: bool) -> El {
        if animations {
            element
                .transition(Transition::opacity())
                .transition_motion(self.enter, self.exit)
        } else {
            element.transition(Transition::none())
        }
    }
}

/// Rows folding away as a list closes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fold {
    /// The spring rows and their height changes move on.
    pub layout: Spring,
    /// How a row appears when its deck opens.
    pub enter: Spring,
    /// How a row leaves when its deck closes.
    pub exit: Spring,
}

impl Fold {
    /// Applies the fold's layout spring and its row curves. The caller keeps
    /// the travel effect, which depends on which row is folding.
    #[must_use]
    pub fn apply(self, element: El, animations: bool) -> El {
        if animations {
            element
                .transition_motion(self.enter, self.exit)
                .fold_glide(self.layout)
        } else {
            element
                .transition(Transition::none())
                .transition_motion(Anim::INSTANT, Anim::INSTANT)
                .fold_glide(Spring::NONE)
        }
    }
}

/// Whether a control holds the eye.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttentionState {
    Rest,
    Attentive,
}

/// A control asking for the eye without looping: while it holds attention it
/// rests slightly larger, and it grows there on a short spring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Attention {
    /// The scale it rests at while it wants attention.
    pub scale: f32,
    pub spring: Spring,
}

impl Attention {
    /// Settles `element` into or out of its attentive size. Pass the state on
    /// every build so both directions use `spring`; off, it lands at once.
    #[expect(
        clippy::too_many_arguments,
        reason = "a preset takes the element, its state, and the app's switch"
    )]
    #[must_use]
    pub fn apply(
        self,
        element: El,
        state: AttentionState,
        animations: bool,
    ) -> El {
        let spring = land(self.spring, animations);
        let scale = match state {
            AttentionState::Rest => 1.0,
            AttentionState::Attentive => self.scale,
        };
        element
            .scale(scale)
            .scale_motion(spring)
            .motion_intent(MotionIntent::OVERSHOOT)
    }
}

/// Whether a control's action was just refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RejectedState {
    Clear,
    Rejected,
}

/// A refused action: a short out-and-back nudge the eye reads once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rejected {
    /// How far the control moves away from its rest spot, in points.
    pub distance: f32,
    pub spring: Spring,
}

impl Rejected {
    /// Nudges `element` away while `state` is rejected, and back when it
    /// clears. Pass the state on every build so the return leg keeps `spring`.
    #[expect(
        clippy::too_many_arguments,
        reason = "a preset takes the element, its state, and the app's switch"
    )]
    #[must_use]
    pub fn apply(
        self,
        element: El,
        state: RejectedState,
        animations: bool,
    ) -> El {
        if !animations {
            return element;
        }
        let away = match state {
            RejectedState::Clear => 0.0,
            RejectedState::Rejected => -self.distance,
        };
        element
            .offset(away, 0.0)
            .offset_motion(self.spring)
            .motion_intent(MotionIntent::RECOIL | MotionIntent::JIGGLE)
    }
}

/// Every animation ranki-ui draws, named by what it is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Animations {
    /// Pointer arrivals and leaves on interactive controls.
    pub hover: Pair,
    /// Presses on interactive controls.
    pub press: Pair,
    /// Small state changes inside a control.
    pub settle: Spring,
    /// Rows folding away with their deck.
    pub fold: Fold,
    /// Dialogs, menus, sheets, and popups.
    pub overlay: Presence,
    /// Notifications.
    pub toast: Presence,
    /// The study card and its answer.
    pub stage: Presence,
    /// A control asking for the eye.
    pub attention: Attention,
    /// A refused action.
    pub rejected: Rejected,
}

/// The app's animation list. Edit here; every screen follows.
#[must_use]
pub fn animations() -> Animations {
    Animations {
        hover: Pair {
            enter: Anim::INSTANT,
            exit: Anim::new(Curve::tween(0.1, Easing::EASE_OUT)),
        },
        press: Pair {
            enter: Anim::new(Curve::Spring(motion::INSTANT)),
            exit: Anim::new(Curve::Spring(motion::SNAP)),
        },
        settle: motion::SETTLE,
        fold: Fold {
            layout: motion::SNAP,
            enter: motion::SNAP,
            exit: motion::SNAP_EXIT,
        },
        overlay: Presence {
            effect: Transition::opacity(),
            enter: Anim::INSTANT,
            exit: Anim::new(Curve::tween(OVERLAY_EXIT, Easing::EASE_OUT)),
        },
        toast: Presence {
            effect: Transition::offset(0.0, TOAST_RISE)
                .combined(Transition::opacity()),
            enter: Anim::new(Curve::Spring(motion::SETTLE)),
            exit: Anim::new(Curve::Spring(motion::SETTLE_EXIT)),
        },
        stage: Presence {
            effect: Transition::opacity(),
            enter: Anim::new(Curve::ease_in_out(0.12)),
            exit: Anim::new(Curve::ease_in_out(0.12)),
        },
        attention: Attention {
            scale: 1.03,
            spring: motion::POP,
        },
        rejected: Rejected {
            distance: REJECTED_NUDGE,
            spring: motion::SNAP,
        },
    }
}

/// `spring` when animations play, [`Spring::NONE`] when they are off. For the
/// render-thread tracks that the shell cannot land for the app: a sidebar
/// following a drag, a toast countdown.
#[must_use]
pub const fn land(spring: Spring, animations: bool) -> Spring {
    if animations { spring } else { Spring::NONE }
}

#[cfg(test)]
mod tests {
    use super::{animations, land};
    use rune::{Anim, Spring, Transition};

    #[test]
    fn every_animation_moves() {
        let list = animations();
        assert!(list.settle.duration > 0.0);
        assert!(list.fold.layout.duration > 0.0);
        assert!(list.fold.enter.duration > 0.0);
        assert!(list.fold.exit.duration > 0.0);
        assert!(list.attention.scale > 1.0);
        assert!(list.rejected.distance > 0.0);
        for curve in [
            list.hover.exit,
            list.press.enter,
            list.press.exit,
            list.overlay.exit,
            list.toast.enter,
            list.toast.exit,
            list.stage.enter,
            list.stage.exit,
        ] {
            assert!(
                curve.curve.logical_duration() > 0.0,
                "{curve:?} does not move"
            );
        }
        for instant in [list.hover.enter, list.overlay.enter] {
            assert_eq!(instant, Anim::INSTANT, "{instant:?} should be a cut");
        }
        assert_eq!(list.overlay.effect, Transition::opacity());
        assert_eq!(list.stage.effect, Transition::opacity());
        assert_ne!(list.toast.effect, Transition::identity());
    }

    #[test]
    fn reduced_motion_lands_render_thread_tracks() {
        let list = animations();
        assert_eq!(land(list.settle, false), Spring::NONE);
        assert_eq!(land(list.settle, true), list.settle);
    }

    #[test]
    fn turning_animations_off_lands_presence_and_curves() {
        let list = animations();
        assert_eq!(list.overlay.effect_at(false), Transition::none());
        assert_eq!(list.stage.enter_at(false), Anim::INSTANT);
        assert_eq!(list.stage.exit_at(false), Anim::INSTANT);
        assert_eq!(list.toast.enter_at(true), list.toast.enter);
    }
}
