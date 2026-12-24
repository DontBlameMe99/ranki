use std::sync::atomic::{AtomicBool, Ordering};

static KEEP_SCREEN_AWAKE: AtomicBool = AtomicBool::new(false);

pub fn set_keep_screen_awake(keep: bool) {
    KEEP_SCREEN_AWAKE.store(keep, Ordering::Relaxed);
}

#[must_use]
pub fn keep_screen_awake() -> bool {
    KEEP_SCREEN_AWAKE.load(Ordering::Relaxed)
}
