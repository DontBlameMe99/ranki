package dev.ranki.android

/**
 * Tells the Rust app when the activity comes back to the foreground.
 *
 * Rune's Android host reports no window focus, so this is the only signal the
 * app has that it was away. It syncs with AnkiWeb on the frame after this call.
 */
object RankiLifecycle {
    external fun nativeForeground()
}
