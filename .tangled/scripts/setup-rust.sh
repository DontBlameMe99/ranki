#!/usr/bin/env bash
set -eo pipefail
toolchain="${RUST_TOOLCHAIN:-stable}"
export RUSTUP_HOME="${RUSTUP_HOME:-$PWD/.cache/rustup}"
export CARGO_HOME="${CARGO_HOME:-$PWD/.cache/cargo}"
export CARGO_NET_GIT_FETCH_WITH_CLI=true
mkdir -p "$RUSTUP_HOME" "$CARGO_HOME"
args=(--profile minimal --target x86_64-unknown-linux-musl --component rustfmt --component clippy)
for target in "$@"; do
  args+=(--target "$target")
done
rustup toolchain install "$toolchain" "${args[@]}" >&2
tc="$RUSTUP_HOME/toolchains/${toolchain}-x86_64-unknown-linux-gnu"
if [ ! -d "$tc" ]; then
  tc="$(find "$RUSTUP_HOME/toolchains" -maxdepth 1 -mindepth 1 -type d -name "${toolchain}-*" | head -n1)"
fi
[ -d "$tc/bin" ] || { echo "rust toolchain directory not found" >&2; exit 1; }
ld="$(gcc -print-file-name=ld-linux-x86-64.so.2)"
gcc_lib="$(dirname "$(gcc -print-file-name=libgcc_s.so.1)")"
rpath="\$ORIGIN/../lib:$(dirname "$ld"):$gcc_lib"
while IFS= read -r -d '' bin; do
  if file "$bin" | grep -q 'ELF'; then
    patchelf --set-interpreter "$ld" --set-rpath "$rpath" "$bin" 2>/dev/null || true
  fi
done < <(find "$tc/bin" -maxdepth 1 -type f -executable -print0)
PATH="$tc/bin:$PATH" "$tc/bin/cargo" fetch --locked >&2
printf 'export RUSTUP_HOME=%q\n' "$RUSTUP_HOME"
printf 'export CARGO_HOME=%q\n' "$CARGO_HOME"
printf 'export CARGO_NET_GIT_FETCH_WITH_CLI=true\n'
printf "export PATH=%q:\$PATH\n" "$tc/bin"
