#!/usr/bin/env bash
# Renders every screen headlessly with the same view the window draws.
set -euo pipefail

cd "$(dirname "$0")/.."
mode="${1:-check}"

if [[ "$mode" != "check" ]]; then
  echo "usage: $0" >&2
  exit 2
fi

mkdir -p .tmp
dir="$(mktemp -d -p "$PWD/.tmp" ranki-visual.XXXXXX)"
data="$dir/data"
config="$dir/config"
cache="$dir/cache"
mkdir -p "$config/ranki" "$cache/ranki" "$data/ranki/collection.media"
cat > "$config/ranki/config.toml" <<'EOF'
[ui]
theme = "dark"
reduce_motion = true
EOF

nix develop --command cargo build -p ranki >/dev/null
bin="$PWD/target/debug/ranki"

seed() {
  env XDG_CONFIG_HOME="$config" XDG_DATA_HOME="$data" XDG_CACHE_HOME="$cache" \
    RANKI_CACHE_DIR="$cache/ranki" "$bin" --no-sync "$@"
}

seed deck-create 'rbbk::spanish' >/dev/null
deck_id="$(seed decks | awk -F '\t' '$2 == "rbbk::spanish" {print $1}')"
seed add-note --model Basic --deck "$deck_id" \
  --field 'Question?' --field 'Answer!' >/dev/null
seed add-note --model Cloze --deck "$deck_id" \
  --field 'The {{c1::capital}} is Paris.' --field 'Remember it' >/dev/null
seed deck-create 'rbbk::electrical_engineering' >/dev/null
[[ -f "$data/ranki/collection.anki2" ]]

snap() {
  local name="$1"
  local size="$2"
  local scene="$3"
  env XDG_CONFIG_HOME="$config" XDG_DATA_HOME="$data" \
    XDG_CACHE_HOME="$cache" RANKI_CACHE_DIR="$cache/ranki" \
    "$bin" gui -- --snap "$dir/$name.png" --size "$size" --scale 1 \
    --theme dark --settle --scene "$scene" >"$dir/$name.log" 2>&1
}

for scene in decks browse question answer typing typing-answer add add-long add-typst add-typst-error add-occlusion statistics settings deck-options filtered-deck study-ahead caught-up import-csv help toast confirm; do
  snap "$scene" 1280x800 "$scene"
done
for scene in decks browse question answer typing typing-answer add add-long add-typst add-typst-error add-occlusion statistics settings deck-options filtered-deck study-ahead caught-up import-csv toast; do
  snap "phone-$scene" 390x844 "$scene"
done

printf 'Screenshots:\n'
printf '%s\n' "$dir"/*.png
printf 'Temporary directory: %s\n' "$dir"
