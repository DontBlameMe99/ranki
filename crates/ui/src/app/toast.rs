//! Toast messages: their tone, their text, and how long they live.

/// Tone of a toast. The icon carries the tone and the message carries the
/// reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub kind: ToastKind,
    pub text: String,
    /// Monotonic id so the toast's fade replays for each new message and a
    /// dismissal targets exactly one card.
    pub seq: u64,
    /// Frame clock value at which this message retires.
    pub expires: f64,
}

/// A hovered card whose countdown, and the cards stacked above it, stay up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToastHold {
    /// The card the pointer rests on.
    pub seq: u64,
    /// Frame clock value the countdowns were last slid forward to.
    pub since: f64,
}

/// How long a toast stays on screen, in seconds.
pub const TOAST_LIFETIME: f64 = 5.0;
/// How many messages the stack keeps. Older ones leave first.
pub const MAX_TOASTS: usize = 4;
/// Shown when an outside process changed the collection since the last check.
pub const EXTERNAL_CHANGE_MESSAGE: &str = "Collection changed outside Ranki. Reload before grading, undoing, or saving notes.";
