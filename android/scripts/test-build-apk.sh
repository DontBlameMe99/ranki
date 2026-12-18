#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$HERE/../.." && pwd)"

mkdir -p "$REPO_ROOT/.tmp"
TMP="$(mktemp -p "$REPO_ROOT/.tmp" -d)"
trap 'rm -rf "$TMP"' EXIT

fail() {
  printf 'FAIL: %s\n' "$*" >&2
  exit 1
}

contains() {
  grep -Fq -- "$2" "$1"
}

assert_contains() {
  contains "$1" "$2" || fail "expected to find: $2"
}

assert_not_contains() {
  if contains "$1" "$2"; then
    fail "expected not to find: $2"
  fi
}

assert_contains "$REPO_ROOT/android/app/src/main/AndroidManifest.xml" \
  "dev.rune.RuneActivity"
assert_contains "$REPO_ROOT/android/app/src/main/AndroidManifest.xml" \
  'android:theme="@style/Theme.Ranki"'
[[ -f "$REPO_ROOT/android/app/src/main/res/values/themes.xml" ]] \
  || fail "the launch theme is missing"
assert_contains "$REPO_ROOT/android/app/src/main/res/values/themes.xml" \
  "android:windowBackground"
assert_contains "$REPO_ROOT/android/app/src/main/res/drawable/launch_background.xml" \
  "ranki_launch_background"
assert_contains "$REPO_ROOT/android/app/src/main/AndroidManifest.xml" \
  "dev.rune.lib_name"
assert_contains "$REPO_ROOT/android/app/src/main/AndroidManifest.xml" \
  "dev.rune.RuneClipboardProvider"
assert_contains "$REPO_ROOT/android/app/build.gradle" \
  "org.jetbrains.kotlin.android"
assert_contains "$REPO_ROOT/android/build.gradle" \
  "org.jetbrains.kotlin.android"
assert_not_contains "$REPO_ROOT/android/app/build.gradle" \
  "games-activity"
[[ -f "$REPO_ROOT/android/app/src/main/java/dev/rune/RuneView.kt" ]] \
  || fail "Rune's Kotlin host is missing"
assert_contains "$REPO_ROOT/crates/bin/src/lib.rs" "mod android;"
assert_contains "$REPO_ROOT/crates/bin/src/android.rs" \
  "rune::android_main!(start);"
# The JNI export and the Kotlin declaration are one name split in two: rename
# either and the app still builds while every return to it stops syncing.
assert_contains "$REPO_ROOT/crates/bin/src/android.rs" \
  "Java_dev_ranki_android_RankiLifecycle_nativeForeground"
assert_contains \
  "$REPO_ROOT/android/app/src/main/java/dev/ranki/android/RankiLifecycle.kt" \
  "external fun nativeForeground()"
assert_contains "$REPO_ROOT/android/app/src/main/java/dev/rune/RuneActivity.kt" \
  "RankiLifecycle.nativeForeground()"
assert_contains "$REPO_ROOT/crates/bin/src/android.rs" \
  "Java_dev_ranki_android_RankiLifecycle_nativeKeepsScreenAwake"
assert_contains \
  "$REPO_ROOT/android/app/src/main/java/dev/ranki/android/RankiLifecycle.kt" \
  "external fun nativeKeepsScreenAwake(): Boolean"
assert_contains "$REPO_ROOT/android/app/src/main/java/dev/rune/RuneView.kt" \
  "RankiLifecycle.nativeKeepsScreenAwake()"

SDK="$TMP/sdk"
PROJECT="$TMP/project"
mkdir -p "$SDK/ndk/25.2.9519653" "$SDK/ndk/27.1.12297006" "$TMP/bin"
mkdir -p "$PROJECT/android/scripts" "$PROJECT/android/app/src/main"
cp "$HERE/build-apk.sh" "$PROJECT/android/scripts/build-apk.sh"
chmod +x "$PROJECT/android/scripts/build-apk.sh"
: > "$PROJECT/Cargo.toml"

cat > "$TMP/bin/cargo" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf 'NDK=%s\n' "${ANDROID_NDK_HOME:-}" >> "$CARGO_LOG"
printf 'CARGO=%s\n' "$*" >> "$CARGO_LOG"
if [[ "${1:-}" == ndk && "${2:-}" == --version ]]; then
  echo "cargo-ndk 4.1.2"
  exit 0
fi
output=""
previous=""
targets=()
for arg in "$@"; do
  case "$previous" in
    --output-dir|-o) output="$arg" ;;
    --target|-t) targets+=("$arg") ;;
  esac
  previous="$arg"
done
[[ -n "$output" ]] || exit 1
[[ ${#targets[@]} -gt 0 ]] || exit 1
for target in "${targets[@]}"; do
  [[ ! -e "$output/$target/libranki.so" ]] || exit 1
done
for target in "${targets[@]}"; do
  mkdir -p "$output/$target"
  : > "$output/$target/libranki.so"
done
STUB

cat > "$PROJECT/android/gradlew" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf 'GRADLE=%s\n' "$*" >> "$GRADLE_LOG"
project=""
task=""
while (( $# > 0 )); do
  case "$1" in
    -p) project="$2"; shift 2 ;;
    assembleDebug|assembleRelease) task="$1"; shift ;;
    *) shift ;;
  esac
done
[[ -n "$project" && -n "$task" ]] || exit 1
case "$task" in
  assembleDebug) variant=debug; artifact=app-debug.apk ;;
  assembleRelease) variant=release; artifact=app-release-unsigned.apk ;;
esac
mkdir -p "$project/app/build/outputs/apk/$variant"
: > "$project/app/build/outputs/apk/$variant/$artifact"
STUB
chmod +x "$TMP/bin/cargo" "$PROJECT/android/gradlew"

SCRIPT="$PROJECT/android/scripts/build-apk.sh"
export CARGO="$TMP/bin/cargo"
export CARGO_LOG="$TMP/cargo.log"
export GRADLE_LOG="$TMP/gradle.log"
export ANDROID_HOME="$SDK"
unset ANDROID_SDK_ROOT ANDROID_NDK_HOME NDK_HOME RANKI_ABIS

: > "$CARGO_LOG"
: > "$GRADLE_LOG"
"$SCRIPT" debug > "$TMP/output.log"
assert_contains "$CARGO_LOG" "NDK=$SDK/ndk/27.1.12297006"
assert_contains "$CARGO_LOG" "CARGO=ndk --target arm64-v8a --target x86_64 --platform 26 --output-dir $PROJECT/android/app/src/main/jniLibs build --manifest-path $PROJECT/Cargo.toml --package ranki --no-default-features --lib"
assert_not_contains "$CARGO_LOG" "CARGO=ndk --target arm64-v8a --target x86_64 --platform 26 --output-dir $PROJECT/android/app/src/main/jniLibs build --manifest-path $PROJECT/Cargo.toml --package ranki --no-default-features --lib --release"
assert_contains "$GRADLE_LOG" "GRADLE=-p $PROJECT/android --no-daemon assembleDebug"
assert_contains "$TMP/output.log" "APK: $PROJECT/android/app/build/outputs/apk/debug/app-debug.apk"
assert_contains "$TMP/output.log" "Rust -> $PROJECT/android/app/src/main/jniLibs/x86_64/libranki.so"

: > "$CARGO_LOG"
: > "$GRADLE_LOG"
"$SCRIPT" release > "$TMP/output.log"
assert_contains "$CARGO_LOG" "CARGO=ndk --target arm64-v8a --target x86_64 --platform 26 --output-dir $PROJECT/android/app/src/main/jniLibs build --manifest-path $PROJECT/Cargo.toml --package ranki --no-default-features --lib --release"
assert_contains "$GRADLE_LOG" "GRADLE=-p $PROJECT/android --no-daemon assembleRelease"
assert_contains "$TMP/output.log" "APK: $PROJECT/android/app/build/outputs/apk/release/app-release-unsigned.apk"

: > "$CARGO_LOG"
RANKI_ABIS="x86_64" "$SCRIPT" debug > /dev/null
assert_contains "$CARGO_LOG" "CARGO=ndk --target x86_64 --platform 26"
assert_not_contains "$CARGO_LOG" "--target arm64-v8a"

mkdir -p "$PROJECT/android/app/src/main/jniLibs/arm64-v8a"
: > "$PROJECT/android/app/src/main/jniLibs/arm64-v8a/libranki.so"
: > "$PROJECT/android/app/src/main/jniLibs/arm64-v8a/stale.so"
RANKI_ABIS="x86_64" "$SCRIPT" debug > /dev/null
[[ ! -e "$PROJECT/android/app/src/main/jniLibs/arm64-v8a" ]] \
  || fail "libraries from an earlier build were left for packaging"

: > "$CARGO_LOG"
if RANKI_ABIS="mips" "$SCRIPT" debug 2> "$TMP/error.log" > /dev/null; then
  fail "unsupported ABI was accepted"
fi
assert_contains "$TMP/error.log" "unsupported ABI in RANKI_ABIS: mips"
assert_not_contains "$CARGO_LOG" "CARGO=ndk --target"

: > "$GRADLE_LOG"
if "$SCRIPT" staging > /dev/null 2>&1; then
  fail "invalid variant was accepted"
fi
if "$SCRIPT" debug extra > /dev/null 2>&1; then
  fail "extra argument was accepted"
fi
[[ ! -s "$GRADLE_LOG" ]] || fail "invalid invocation reached Gradle"

: > "$CARGO_LOG"
ANDROID_NDK_HOME="$SDK/ndk/25.2.9519653" "$SCRIPT" debug > /dev/null
assert_contains "$CARGO_LOG" "NDK=$SDK/ndk/25.2.9519653"

: > "$CARGO_LOG"
if ANDROID_HOME="$TMP/nope" "$SCRIPT" debug 2> "$TMP/error.log" > /dev/null; then
  fail "missing SDK was accepted"
fi
assert_contains "$TMP/error.log" "ANDROID_HOME"
[[ ! -s "$CARGO_LOG" ]] || fail "cargo ran without an SDK"

printf 'ok: script checks passed\n'
