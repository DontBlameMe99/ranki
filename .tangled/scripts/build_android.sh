#!/usr/bin/env bash
set -eo pipefail
mode="${1:-release}"
out="${2:-}"
signed="${3:-false}"
case "$mode" in debug|release) ;; *) echo "mode must be debug or release" >&2; exit 1 ;; esac
case "$signed" in true|false) ;; *) echo "signed must be true or false" >&2; exit 1 ;; esac
export NIXPKGS_ALLOW_UNFREE=1
export NIXPKGS_ACCEPT_ANDROID_SDK_LICENSE=1
export GRADLE_USER_HOME="$PWD/.cache/gradle"
export CARGO_BUILD_JOBS=4
export CARGO_PROFILE_RELEASE_LTO=off
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
export CARGO_PROFILE_RELEASE_OPT_LEVEL=z
if [ -d target ]; then find target -type f -exec touch {} +; fi
sdk="$(nix --extra-experimental-features 'nix-command flakes' build --no-link --print-out-paths --impure --expr '
let
  flake = builtins.getFlake "nixpkgs";
  pkgs = flake.legacyPackages.x86_64-linux;
  sdk = pkgs.androidenv.composeAndroidPackages {
    platformVersions = [ "36" ];
    buildToolsVersions = [ "36.0.0" ];
    cmakeVersions = [ "3.22.1" ];
    includeNDK = true;
    ndkVersion = "28.2.13676358";
    includeEmulator = false;
    includeSystemImages = false;
  };
in sdk.androidsdk
')"
mkdir -p .release
printf '%s\n' "$sdk" > .release/android-sdk
export ANDROID_HOME="$sdk/libexec/android-sdk"
export ANDROID_SDK_ROOT="$ANDROID_HOME"
ANDROID_NDK_HOME="$(find "$ANDROID_HOME/ndk" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -1)"
export ANDROID_NDK_HOME
export PATH="$ANDROID_HOME/platform-tools:$ANDROID_HOME/build-tools/36.0.0:$ANDROID_HOME/cmdline-tools/24.0/bin:$PATH"
JAVA_HOME="$(dirname "$(dirname "$(readlink -f "$(command -v java)")")")"
export JAVA_HOME
rust_bin="$(.tangled/scripts/setup-rust.sh aarch64-linux-android x86_64-linux-android)"
export PATH="$rust_bin:$PATH"
printf '\nandroid.aapt2FromMavenOverride=%s\n' "$ANDROID_HOME/build-tools/36.0.0/aapt2" >> android/gradle.properties
android/scripts/build-apk.sh "$mode"
if [ "$mode" = "release" ]; then
  apk="android/app/build/outputs/apk/release/app-release-unsigned.apk"
  if [ ! -f "$apk" ]; then apk="android/app/build/outputs/apk/release/app-release.apk"; fi
else
  apk="android/app/build/outputs/apk/debug/app-debug.apk"
fi
[ -f "$apk" ] || { echo "missing APK: $apk" >&2; exit 1; }
if [ "$signed" = "true" ]; then
  [ "$mode" = "release" ] || { echo "signed build requires release mode" >&2; exit 1; }
  : "${ANDROID_KEYSTORE_PASSWORD:?ANDROID_KEYSTORE_PASSWORD secret is missing}"
  : "${ANDROID_KEY_ALIAS:?ANDROID_KEY_ALIAS secret is missing}"
  : "${ANDROID_CERT_SHA256:?ANDROID_CERT_SHA256 secret is missing}"
  b64=""
  found_chunks=0
  for n in $(env | sed -n 's/^ANDROID_KEYSTORE_BASE64_\([0-9][0-9]*\)=.*/\1/p' | sort -n); do
    var="ANDROID_KEYSTORE_BASE64_$n"
    b64="$b64${!var}"
    found_chunks=1
  done
  if [ "$found_chunks" -ne 1 ] && [ -n "${ANDROID_KEYSTORE_BASE64:-}" ]; then
    b64="$ANDROID_KEYSTORE_BASE64"
  fi
  [ -n "$b64" ] || { echo "ANDROID_KEYSTORE_BASE64 secret is missing" >&2; exit 1; }
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' EXIT
  printf '%s' "$b64" | base64 -d > "$work/release.keystore"
  version="${RANKI_VERSION:-$(sed -nE 's/^version[[:space:]]*=[[:space:]]*"([^"]+)".*/\1/p' Cargo.toml | head -n1)}"
  out="${out:-dist/ranki-$version-android.apk}"
  mkdir -p "$(dirname "$out")"
  build_tools="$ANDROID_HOME/build-tools/36.0.0"
  key_pass="${ANDROID_KEY_PASSWORD:-$ANDROID_KEYSTORE_PASSWORD}"
  "$build_tools/zipalign" -f 4 "$apk" "$work/aligned.apk"
  "$build_tools/apksigner" sign \
    --ks "$work/release.keystore" \
    --ks-pass "pass:$ANDROID_KEYSTORE_PASSWORD" \
    --ks-key-alias "$ANDROID_KEY_ALIAS" \
    --key-pass "pass:$key_pass" \
    --out "$out" "$work/aligned.apk"
  "$build_tools/zipalign" -c 4 "$out"
  certs="$("$build_tools/apksigner" verify --print-certs "$out")"
  printf '%s\n' "$certs"
  hex() { tr -d ':' | tr 'A-F' 'a-f' | tr -cd '0-9a-f'; }
  want="$(tr 'A-F' 'a-f' <<<"${ANDROID_CERT_SHA256##*[Ss][Hh][Aa]256}" | hex)"
  if [ "${#want}" -ne 64 ] || ! grep -q "certificate SHA-256 digest: $want$" <<<"$certs"; then
    echo "APK is not signed with certificate $want" >&2
    exit 1
  fi
else
  if [ -z "$out" ]; then
    if [ "$mode" = "release" ]; then
      version="${RANKI_VERSION:-$(sed -nE 's/^version[[:space:]]*=[[:space:]]*"([^"]+)".*/\1/p' Cargo.toml | head -n1)}"
      out="dist/ranki-$version-android-unsigned.apk"
    else
      out="dist/ranki-android-debug.apk"
    fi
  fi
  mkdir -p "$(dirname "$out")"
  cp "$apk" "$out"
fi
ls -lh "$out"
