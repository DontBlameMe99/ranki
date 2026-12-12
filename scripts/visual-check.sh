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
io_deck="$(seed decks | awk -F '\t' '$2 == "rbbk::electrical_engineering" {print $1}')"
convert -size 720x340 gradient:'#4c566a'-'#2e3440' "$dir/diagram.png"
seed add-image-occlusion --deck "$io_deck" --image "$dir/diagram.png" \
  --occlusion '{{c1::image-occlusion:rect:left=0.1:top=0.7:width=0.15:height=0.12}}' \
  --occlusion '{{c2::image-occlusion:ellipse:left=0.4:top=0.7:rx=0.08:ry=0.06}}' \
  --occlusion '{{c3::image-occlusion:polygon:left=0.6:top=0.7:width=0.15:height=0.15:points=0.6,0.85 0.7,0.7 0.8,0.85}}' \
  --occlusion '{{c0::image-occlusion:text:left=0.05:top=0.05:text=Memory hierarchy:scale=1:fs=0.06}}' \
  --header 'Memory hierarchy' --back-extra 'The tiers of memory.' >/dev/null
[[ -f "$data/ranki/collection.anki2" ]]

# The deck table starts below the fold on a phone, so the chip scenes scroll
# the decks page first. Rune needs a phased wheel to move it.
cat > "$dir/scroll-page.json" <<'WHEEL'
[
  {"t": 0.1, "type": "wheel", "x": 195, "y": 500, "dy": -400, "phase": "began", "wait_s": 0.1},
  {"t": 0.2, "type": "wheel", "x": 195, "y": 500, "dy": -400, "phase": "moved", "wait_s": 0.1},
  {"t": 0.3, "type": "wheel", "x": 195, "y": 500, "dy": -400, "phase": "ended", "wait_s": 0.5}
]
WHEEL

# One screenshot of one scene. A fourth argument drives input first.
snap() {
  local name="$1"
  local size="$2"
  local scene="$3"
  local script=("${@:4}")
  env XDG_CONFIG_HOME="$config" XDG_DATA_HOME="$data" \
    XDG_CACHE_HOME="$cache" RANKI_CACHE_DIR="$cache/ranki" \
    "$bin" gui -- --snap "$dir/$name.png" --size "$size" --scale 1 \
    --theme dark --settle --scene "$scene" "${script[@]}" \
    >"$dir/$name.log" 2>&1
}

for scene in decks browse question answer typing typing-answer question-rich answer-rich add add-long add-typst add-typst-error add-occlusion edit-occlusion statistics settings settings-amoled deck-options filtered-deck study-ahead caught-up import-csv export-deck import-deck exam-chip exam-dialog exam-dialog-infeasible exam-consolidate note-types note-types-selected tags tags-selected tags-many tags-confirm help help-editing toast confirm sync-running sync-conflict sync-conflict-review sync-conflict-edit; do
  snap "$scene" 1280x800 "$scene"
done
for scene in decks browse question answer typing typing-answer question-rich answer-rich add add-long add-typst add-typst-error add-occlusion edit-occlusion statistics settings settings-amoled deck-options filtered-deck study-ahead caught-up import-csv export-deck import-deck exam-dialog exam-dialog-infeasible note-types note-types-selected tags tags-selected tags-many tags-confirm help-typing toast sync-running sync-conflict sync-conflict-review sync-conflict-edit; do
  snap "phone-$scene" 390x844 "$scene"
done
for scene in exam-chip exam-consolidate; do
  snap "phone-$scene" 390x844 "$scene" --script "$dir/scroll-page.json"
done

printf 'Screenshots:\n'
printf '%s\n' "$dir"/*.png
printf 'Temporary directory: %s\n' "$dir"
