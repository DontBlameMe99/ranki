#![cfg_attr(
    not(test),
    forbid(
        unsafe_code,
        unused_imports,
        unused_mut,
        dead_code,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::shadow_reuse,
        clippy::todo,
        clippy::unimplemented,
        clippy::dbg_macro,
        clippy::undocumented_unsafe_blocks,
        clippy::indexing_slicing,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::cast_precision_loss,
        clippy::arithmetic_side_effects,
        clippy::multiple_unsafe_ops_per_block,
        clippy::wildcard_imports,
        clippy::enum_glob_use,
        clippy::unused_result_ok,
        clippy::allow_attributes,
        clippy::missing_panics_doc,
        clippy::unsafe_derive_deserialize,
        clippy::cast_ptr_alignment,
        clippy::result_unit_err,
        clippy::or_fun_call,
        clippy::expect_fun_call,
        clippy::cast_lossless,
        clippy::vec_resize_to_zero,
        clippy::clone_on_ref_ptr,
        clippy::rc_buffer,
        clippy::arc_with_non_send_sync,
        clippy::wildcard_enum_match_arm,
        clippy::match_same_arms,
        clippy::single_match_else,
        clippy::missing_const_for_fn,
        clippy::redundant_pub_crate,
        clippy::option_if_let_else,
        clippy::needless_pass_by_ref_mut,
        clippy::integer_division,
        clippy::use_self,
        clippy::redundant_clone,
        clippy::collapsible_if,
        clippy::excessive_nesting,
        clippy::explicit_auto_deref,
        clippy::explicit_iter_loop,
        clippy::float_cmp,
        clippy::fn_params_excessive_bools,
        clippy::manual_pattern_char_comparison,
        clippy::needless_borrow,
        clippy::needless_pass_by_value,
        clippy::redundant_closure,
        clippy::semicolon_if_nothing_returned,
        clippy::struct_excessive_bools,
        clippy::struct_field_names,
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::type_complexity,
        clippy::unnecessary_wraps,
        clippy::unused_async_trait_impl,
        clippy::unused_self,
        clippy::useless_conversion
    )
)]
//! Ranki's motion vocabulary: the named animations ranki-ui draws, in one list.
//! Screen code asks [`animations`] for a behavior instead of picking a spring:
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
//! This list is the whole tuning surface for ranki-ui's own animations.
use rune::tok::motion;
use rune::{Anim, Curve, Easing, El, Spring, Transition};
use std::sync::OnceLock;

const TOAST_RISE: f32 = 12.0;
const RAIL_TOGGLE: f32 = 0.28;
const RAIL_TEXT: f32 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pair {
    pub enter: Anim,
    pub exit: Anim,
}

impl Pair {
    #[must_use]
    pub fn hover(self, element: El) -> El {
        element.token_hover_motion(self.enter, self.exit)
    }

    /// Animations off lands the press track instant on this control: no ancestor can land it at once.
    #[must_use]
    pub fn press_at(self, element: El, animations: bool) -> El {
        if animations {
            self.press(element)
        } else {
            element.token_press_motion(Anim::INSTANT, Anim::INSTANT)
        }
    }

    #[must_use]
    pub fn press(self, element: El) -> El {
        element.token_press_motion(self.enter, self.exit)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Presence {
    pub effect: Transition,
    pub enter: Anim,
    pub exit: Anim,
}

impl Presence {
    #[must_use]
    pub fn effect_at(self, animations: bool) -> Transition {
        if animations {
            self.effect
        } else {
            Transition::none()
        }
    }

    #[must_use]
    pub const fn enter_at(self, animations: bool) -> Anim {
        if animations {
            self.enter
        } else {
            Anim::INSTANT
        }
    }

    #[must_use]
    pub const fn exit_at(self, animations: bool) -> Anim {
        if animations { self.exit } else { Anim::INSTANT }
    }

    #[must_use]
    pub fn apply(self, element: El, animations: bool) -> El {
        element
            .transition(self.effect_at(animations))
            .transition_motion(
                self.enter_at(animations),
                self.exit_at(animations),
            )
    }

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fold {
    pub layout: Spring,
    pub enter: Spring,
    pub exit: Spring,
}

impl Fold {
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Animations {
    pub hover: Pair,
    pub press: Pair,
    pub settle: Spring,
    pub rail: Anim,
    pub rail_text: Anim,
    pub fold: Fold,
    pub overlay: Presence,
    pub toast: Presence,
    pub stage: Presence,
}

fn build_animations() -> Animations {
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
        rail: Anim::new(Curve::tween(RAIL_TOGGLE, Easing::EASE_IN_OUT)),
        rail_text: Anim::new(Curve::tween(RAIL_TEXT, Easing::EASE_IN_OUT)),
        fold: Fold {
            layout: motion::SNAP,
            enter: motion::SNAP,
            exit: motion::SNAP_EXIT,
        },
        overlay: Presence {
            effect: Transition::opacity(),
            enter: Anim::INSTANT,
            exit: Anim::INSTANT,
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
    }
}

#[must_use]
pub fn animations() -> Animations {
    static CACHE: OnceLock<Animations> = OnceLock::new();
    *CACHE.get_or_init(build_animations)
}

#[must_use]
pub const fn land(spring: Spring, animations: bool) -> Spring {
    if animations { spring } else { Spring::NONE }
}

#[must_use]
pub fn land_whole(element: El) -> El {
    element.transition(Transition::none()).instant_changes()
}
