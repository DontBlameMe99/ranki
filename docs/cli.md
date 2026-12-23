# Command line

`ranki --help` lists every command and flag. Related: [search](search.md),
[import and export](import-export.md), [AnkiWeb sync](sync.md),
[AnkiConnect](anki-connect.md), and [MCP](mcp.md).

## Install and launch

```bash
nix profile add git+https://knot.dontblameme.dev/dontblameme.dontblameme.dev/ranki
ranki
```

Run without installing with `nix run git+https://knot.dontblameme.dev/dontblameme.dontblameme.dev/ranki`.

Bare `ranki` opens the review window, and `ranki gui` is the explicit form.
Flags after `--` go to Rune: `ranki gui -- --snap review.png`. When stdout is not
a terminal, bare `ranki` prints help and exits, so scripts use a subcommand.

## Directories

The data directory holds `collection.anki2`, `collection.media/`,
`ranki-sync.json`, and `ranki-shared.json`. `--data-dir` wins, then
`RANKI_DATA_DIR`, then the platform default: `XDG_DATA_HOME/ranki` or
`HOME/.local/share/ranki` on Linux, `XDG_DATA_HOME/ranki` or
`HOME/Library/Application Support/ranki` on macOS, and `LOCALAPPDATA/ranki` on
Windows.

Settings live in `config.toml`, found at `RANKI_CONFIG_DIR/config.toml`, then
`XDG_CONFIG_HOME/ranki/config.toml` or `HOME/.config/ranki/config.toml` on
Linux, `XDG_CONFIG_HOME/ranki/config.toml` or
`HOME/Library/Application Support/ranki/config.toml` on macOS, and
`APPDATA/ranki/config.toml` on Windows. A missing file means defaults.

The cache directory holds `ui-state.json`, which remembers the sidebar width
and the deck a new card goes to. `RANKI_CACHE_DIR` wins, then
`XDG_CACHE_HOME/ranki` or `HOME/.cache/ranki` on Linux, `XDG_CACHE_HOME/ranki` or
`HOME/Library/Caches/ranki` on macOS, and `LOCALAPPDATA/ranki` on Windows.

When `XDG_DATA_HOME` or `XDG_CONFIG_HOME` points somewhere other than
`HOME/.local/share` or `HOME/.config`, a collection or `config.toml` already in
those folders is not read. Move it, or set `RANKI_DATA_DIR` and
`RANKI_CONFIG_DIR`:

```bash
RANKI_DATA_DIR=./ranki-data RANKI_CONFIG_DIR=./ranki-config ranki check
```

## Commands

```bash
ranki decks
ranki deck-create "Languages::Spanish"
ranki due --limit 5
ranki search 'deck:Languages tag:work'
ranki show 1649450000000
ranki add-note --model Basic --deck Default \
  --field "Question" --field "Answer" --tag practice
ranki answer 1649450000000 good
ranki note-edit 123456 --field Updated --field Answer --tag practice
ranki stats --deck Default
ranki models
ranki check
```

```bash
ranki card-suspend 1649450000000
ranki card-unsuspend 1649450000000
ranki card-move 1649450000000 --deck "Languages::Spanish"
ranki card-delete 1649450000000
ranki note-delete 123456
```

Deck ids come from `ranki decks`, and card ids from `due` or `search`. `show`
prints the card, its note, and the note id that `note-edit` takes. `card-info`
is an alias of `show`. A deck argument takes an id or a name, and `add-note`
takes fields in the model's field order.

`card-suspend` and `card-unsuspend` change the queue. `card-delete` removes one
card and deletes its note only when no other cards remain. `note-delete` removes
a note and all of its cards.

## Limits and rollover

```bash
ranki deck-limits Languages::Spanish
ranki deck-limits Languages::Spanish --new 10 --reviews 120
ranki rollover
ranki rollover --set 4
```

`deck-limits` prints `new_per_day` and `reviews_per_day`, and `--new` or
`--reviews` writes them first. Limits are deck options, so they sync and travel
with `.apkg` files, and a deck that shares a preset gets its own preset when you
set a limit. `rollover` prints or sets the hour a new Anki day starts, `0` to
`23`. Limits run from `0` to `9999`, and `0` allows no cards of that type that
day.

The `[defaults]` table in `config.toml` seeds a collection Ranki creates, and
never overwrites one that already exists:

```toml
[defaults]
rollover = 4
new_per_day = 20
reviews_per_day = 200
```

## Frame times

A build with `--features frame-hud` draws a frame-time readout in the window's
top right corner, over every screen and dialog:

```bash
cargo run --features frame-hud -- gui
```

It is a development aid, compiled only into builds that ask for it: a release
carries no readout, no frame hook, and none of the strings or counters behind
it.

```text
144 Hz  144 fps  144 shown  2 missed
gaps 6.9-13.9 ms  update 1.02  encode 0.22  max 6.4 ms
worst paint 0.4  72 frames  0 skipped  3840x2160@2
```

The first line is the display and the cadence: the monitor's refresh rate, the
frames the window drew and the compositor showed per second, and the refreshes a
frame left empty. The second is the time a frame took and the shortest and
longest gap between frames that reached the screen. The third names the slowest
stage with its mean (paint, glyph, layout, text, submit, or present), then the
frames drawn and skipped, and the pixels drawn with the device scale.

All three cover the frames a window drew, so a resting window keeps its last
line instead of drawing frames to report zero. Where the compositor does not
publish presentation times (`wp_presentation`), the `shown` field and the `gaps`
span are left out.

## Completions

```bash
mkdir -p ~/.local/share/bash-completion/completions
ranki completions bash > ~/.local/share/bash-completion/completions/ranki
```

`ranki completions <SHELL>` also writes `fish`, `zsh`, `elvish`, and
`powershell`.

## Scripting

`decks`, `due`, and `show` print tab-separated fields, `search` and `add-note`
print one id per line, and import, export, and sync print short status lines.

`--json` works before or after the subcommand. `decks`, `due`, `search`, `show`,
`card-info`, `models`, `stats`, `deck-limits`, `rollover`, and `answer` print one
JSON object, with rows under `decks`, `cards`, or `models`. `ranki import --json`
reports counts for a merge, or the media count and backup path for a restore.
Errors stay on stderr with a nonzero exit code.

Read commands do not create a collection. On a fresh data directory, run
`ranki check` before `decks`, `due`, `search`, `show`, `card-info`, `models`,
`stats`, `deck-limits`, or `rollover`.
