# Android APK build

`android/` packages the `ranki` cdylib into an APK. Rune's Kotlin host
(`dev.rune.RuneActivity` and `dev.rune.RuneView`, copied from the pinned Rune
revision into `android/app/src/main/java/dev/rune/`) owns the `SurfaceView`, the
frame clock, the soft keyboard, the Back key, system insets and the clipboard,
and drives the Rust side over JNI. There is no `GameActivity`, no `winit` event
loop and no custom entry point beyond `rune::android_main!` in
`crates/bin/src/android.rs`.

The build has two steps:

1. `cargo-ndk` compiles `-p ranki --no-default-features --lib` for
   `aarch64-linux-android` with API 26 and copies the library into
   `android/app/src/main/jniLibs/arm64-v8a/`.
2. The Gradle wrapper runs `assembleDebug` or `assembleRelease` with Android
   Gradle Plugin 8.13.2, the Kotlin Android plugin, and SDK platform 36.

## Prerequisites

- Rust with the `aarch64-linux-android` target. `nix develop` provides it.
- `cargo-ndk` 4.1.2, either from `nix shell nixpkgs#cargo-ndk` or from
  `cargo install cargo-ndk --version 4.1.2 --locked`.
- JDK 17, Android SDK platform 36, build-tools 36, and an NDK. `ANDROID_HOME` or
  `ANDROID_SDK_ROOT` must point at the SDK. The script selects the newest NDK
  under `$ANDROID_HOME/ndk`; `ANDROID_NDK_HOME` overrides that choice.
- Network access on the first Gradle run, to fetch Gradle, the Android Gradle
  plugin and the Kotlin plugin from Google Maven, Maven Central and the Gradle
  plugin portal.

`minSdkVersion` is 26. Vulkan needs API 24 or later, and wgpu's Android path
uses the NDK graphics bindings from API 26. Only `arm64-v8a` is packaged, and the
app needs a device with Vulkan or GLES 3.x.

## Commands

From the repository root:

```bash
nix develop --command bash -lc \
  'nix shell nixpkgs#cargo-ndk --command android/scripts/build-apk.sh debug'
```

```bash
nix develop --command bash -lc \
  'nix shell nixpkgs#cargo-ndk --command android/scripts/build-apk.sh release'
```

The script prints the APK path when it succeeds:

- Debug: `android/app/build/outputs/apk/debug/app-debug.apk`, signed with the SDK
  debug key.
- Release: `android/app/build/outputs/apk/release/app-release-unsigned.apk`.
  Release builds are unsigned by default. Add a `signingConfig` with your own
  keystore in `android/app/build.gradle` only when you need a distributable APK.

Generated libraries, Gradle caches, and APKs are ignored by
`android/.gitignore`. `android/scripts/test-build-apk.sh` checks the manifest,
the Gradle plugins, the Kotlin host files and the script's cargo and Gradle
arguments with stubbed tools; CI runs it on every change.

## Storage

Android resolves the app's private folders the same way the desktop resolves
XDG folders: `RANKI_DATA_DIR` and `RANKI_CONFIG_DIR` win when set. Otherwise the
entry point reads the package name from `/proc/self/cmdline` and uses
`/data/user/0/<package>/files/ranki` for the collection and
`/data/user/0/<package>/files/config/ranki` for settings. Rune's Kotlin host does
not hand its `Context` to Rust, so this is the only path the app can open
without a platform-specific bridge.

Keep the activity name, the `dev.rune.lib_name` metadata and
`windowSoftInputMode="adjustNothing"` in the manifest as they are: Rune's host
depends on all three.
