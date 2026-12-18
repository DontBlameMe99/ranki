package dev.ranki.android

/**
 * Ranki's calls into the Rust app on Android.
 *
 * Rune's Android host reports no window focus, so [nativeForeground] is the
 * only signal the app has that it was away. It syncs with AnkiWeb on the
 * frame after this call.
 *
 * [nativeKeepsScreenAwake] asks whether the Rust app is studying and wants
 * the screen held on.
 */
object RankiLifecycle {
    external fun nativeForeground()
    external fun nativeKeepsScreenAwake(): Boolean
}
