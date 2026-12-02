# Android APK build

`android/` packages the `ranki` cdylib into an APK. Rune's Kotlin host
(`dev.rune.RuneActivity` and `dev.rune.RuneView`, copied from the pinned Rune
revision into `android/app/src/main/java/dev/rune/`) owns the `SurfaceView`, the
frame clock, the soft keyboard, the Back key, system insets and the clipboard,
and drives the Rust side over JNI. There is no `GameActivity`, no `winit` event
loop and no custom entry point beyond `rune::android_main!` in
`crates/bin/src/android.rs`.

## Launch screen

Android splashes and then draws the window while Rune is still making its GPU
device. The theme paints the app's own base color instead of the platform
black: `res/values/colors.xml` holds the light base color, `values-night` the
dark one, and `values-v31/themes.xml` uses it for the system splash too.
`res/drawable/launch_background.xml` is the window background, the app icon
centered on that color. A `SurfaceView` shows an empty, black surface from
`surfaceCreated` until a frame reaches it, and the window clears its own
background where the surface sits, so `RuneActivity` covers it with a dialog
window of the same color and icon and closes that window from
`RuneView.onFirstFrame`. The colors mirror `theme::latte` and `theme::mocha` in
`crates/ui/src/theme.rs`, so changing a base color means changing it in both
places. They follow the system dark mode, not the app's Theme setting: a phone
set to dark with Ranki forced to Light shows the dark cover until the first
frame.

The build has two steps:

1. `cargo-ndk` compiles `-p ranki --no-default-features --lib` for
   `aarch64-linux-android` and `x86_64-linux-android` with API 26 and copies the
   libraries into `android/app/src/main/jniLibs/arm64-v8a/` and
   `android/app/src/main/jniLibs/x86_64/`.
2. The Gradle wrapper runs `assembleDebug` or `assembleRelease` with Android
   Gradle Plugin 8.13.2, the Kotlin Android plugin, and SDK platform 36.

## Prerequisites

- Rust with the `aarch64-linux-android` and `x86_64-linux-android` targets.
  `nix develop` provides both.
- `cargo-ndk` 4.1.2, either from `nix shell nixpkgs#cargo-ndk` or from
  `cargo install cargo-ndk --version 4.1.2 --locked`.
- JDK 17, Android SDK platform 36, build-tools 36, and an NDK. `ANDROID_HOME` or
  `ANDROID_SDK_ROOT` must point at the SDK. The script selects the newest NDK
  under `$ANDROID_HOME/ndk`; `ANDROID_NDK_HOME` overrides that choice.
- Network access on the first Gradle run, to fetch Gradle, the Android Gradle
  plugin and the Kotlin plugin from Google Maven, Maven Central and the Gradle
  plugin portal.

`minSdkVersion` is 26. Vulkan needs API 24 or later, and wgpu's Android path
uses the NDK graphics bindings from API 26. The APK packages `arm64-v8a` and
`x86_64`, so it installs both on phones and on the x86\_64 emulator images;
`RANKI_ABIS` overrides that list. The app needs a device with Vulkan or GLES
3.x.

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

`RANKI_VERSION` sets `versionName`, and `versionCode` follows it as
`major * 1000000 + minor * 1000 + patch`, so a newer release installs over an
older one while minor and patch stay under 1000. Release `0.1.0` is version code
1000, and `0.1.101` is 1101, below `0.2.0` at 2000. A version whose minor or
patch part is 1000 or more, whether it comes from a tag or the workspace, and a
bump that would produce one, are refused, so fix the version or pick a larger
bump.
Without `RANKI_VERSION` both come from the workspace version in `Cargo.toml`.

## Releases

`.github/workflows/release.yml` publishes a release. Run it from the Actions tab
with **Release**, pick `patch` (the default), `minor` or `major`, and it:

1. Reads the newest `v*` tag and the workspace version, takes the higher one, and
   computes the next version.
2. Bumps `Cargo.toml`, refreshes `Cargo.lock` with `cargo update --workspace`, and
   pushes the bump to `main`.
3. Builds `ranki` on Linux x86\_64, macOS arm64 and Windows x86\_64, and the
   release APK for `arm64-v8a` and `x86_64`.
4. Publishes one GitHub release tagged `v<version>` with the Linux and macOS
   tarballs, the Windows zip, `ranki-<version>-android.apk` and `SHA256SUMS`.

Step 2 needs `RELEASE_DEPLOY_KEY`: a deploy key with write access, whose private
key is stored as that repository secret. `main` only accepts pushes that bypass
its ruleset, and a deploy key is the bypass the ruleset allows. Without the
secret the workflow stops before pushing. A failed release can be re-run: the
workspace version already carries the bump, so the next version is computed from
it rather than from the older tag.

The APK is signed with `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`,
`ANDROID_KEY_ALIAS` and `ANDROID_KEY_PASSWORD` when those repository secrets
are set. Without them it is signed with a throwaway key: it installs, but cannot
upgrade over a release signed with another key.

## Storage

Android resolves the app's private folders the same way the desktop resolves
XDG folders: `RANKI_DATA_DIR`, `RANKI_CONFIG_DIR` and `RANKI_CACHE_DIR` win
when set. Otherwise the entry point reads the package name from
`/proc/self/cmdline` and uses `/data/user/0/<package>/files/ranki` for the
collection, `/data/user/0/<package>/files/config/ranki` for settings and
`/data/user/0/<package>/files/cache/ranki` for the UI state file. When the
package path cannot be derived, the cache falls back to `XDG_CACHE_HOME/ranki`
and then `HOME/.cache/ranki`. Only the package folder exists after an install,
so the first launch appends `files` itself and creates both trees. The cache
folder appears when the window first saves its state, and it is a private
subdirectory of `files`, not the platform `cacheDir`. Losing it costs the
window layout and the Add Card draft. Settings are not kept there.

Export collection writes `/data/user/0/<package>/files/ranki/collection.colpkg`
beside the collection, replacing that file each time. Android refuses the
path-based save dialog, so the phone exports without a picker.

An upgraded install keeps any old `files/config/ranki/ui-state.toml` where it
is, and it is not read. A cache path that cannot be resolved is not fatal: the
window then starts from defaults and skips saving state. A missing cache folder
is different, and is recreated by the first save. Rune's Kotlin host does not
hand its `Context` to Rust, so these are the only paths the app can open without
a platform-specific bridge.

Keep the activity name, the `dev.rune.lib_name` metadata and
`windowSoftInputMode="adjustNothing"` in the manifest as they are: Rune's host
depends on all three.
