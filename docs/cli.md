# CLI guide

`ranki --help` lists every command and flag. This guide covers the paths and behaviors that matter from a terminal.

## Install and launch

```bash
nix profile add git+https://github.com/DontBlameMeDev/ranki
ranki
```

Run without installing with `nix run git+https://github.com/DontBlameMeDev/ranki`. In a desktop build, bare `ranki` opens the review window. `ranki gui` is the explicit form. Flags after `--` go to Rune, for example `ranki gui -- --snap review.png`.

When stdout is not a terminal, bare `ranki` prints help and exits. It does not open the GUI or create a collection. Use an explicit subcommand in scripts.

## Data and config directories

Ranki uses the first available source in this order.

Data directory:

1. `--data-dir`
2. `RANKI_DATA_DIR`
3. The platform default, in order below.

<!-- end list -->

- Linux: `XDG_DATA_HOME/ranki`, then `HOME/.local/share/ranki`
- macOS: `XDG_DATA_HOME/ranki`, then `HOME/Library/Application Support/ranki`
- Windows: `LOCALAPPDATA/ranki`

It holds `collection.anki2`, `collection.media/`, `ranki-sync.json`, and `ranki-shared.json`, which lists the packages imports came from.

A collection or `config.toml` written by an earlier release in
`HOME/.local/share/ranki` or `HOME/.config/ranki` stays there. Move the folders,
or set `RANKI_DATA_DIR` and `RANKI_CONFIG_DIR`, to keep using them.

Config file:

1. `RANKI_CONFIG_DIR/config.toml`
2. The platform default, in order below.

<!-- end list -->

- Linux: `XDG_CONFIG_HOME/ranki/config.toml`, then
  `HOME/.config/ranki/config.toml`
- macOS: `XDG_CONFIG_HOME/ranki/config.toml`, then
  `HOME/Library/Application Support/ranki/config.toml`
- Windows: `APPDATA/ranki/config.toml`

A missing config file means defaults.

Cache directory:

1. `RANKI_CACHE_DIR`
2. The platform default, in order below.

<!-- end list -->

- Linux: `XDG_CACHE_HOME/ranki`, then `HOME/.cache/ranki`
- macOS: `XDG_CACHE_HOME/ranki`, then `HOME/Library/Caches/ranki`
- Windows: `LOCALAPPDATA/ranki`

The cache directory holds `ui-state.json`, which is window state only: the last screen, the layout, the deck and browse filters, and the Add Card draft. Settings do not live there. The theme, animation and auto sync choice are written to `config.toml`. Deleting `ui-state.json` resets the layout and filters and discards the draft. Set `RANKI_CACHE_DIR` when no home directory is available, otherwise the GUI runs but keeps no state between launches.

```bash
RANKI_DATA_DIR=./ranki-data RANKI_CONFIG_DIR=./ranki-config ranki check
```

## Everyday commands

```bash
ranki decks
ranki deck-create "Languages::Spanish"
ranki due --limit 5
ranki search 'deck:Languages tag:work'
ranki show 1649450000000
ranki card-info 1649450000000
ranki card-suspend 1649450000000
ranki card-unsuspend 1649450000000
ranki card-move 1649450000000 --deck "Languages::Spanish"
ranki card-delete 1649450000000
ranki note-delete 123456
ranki add-note --model Basic --deck Default \
  --field "Question" --field "Answer" --tag practice
ranki answer 1649450000000 good
ranki stats --deck Default
ranki deck-limits Default
ranki deck-limits Default --new 20 --reviews 200
ranki rollover --set 4
ranki models
ranki note-edit 123456 --field Updated --field Answer --tag practice
ranki check
```

Deck ids come from `ranki decks`. Card ids come from `due` or `search`. `show` prints a note id for `note-edit`. `card-info` is an alias of `show`. `card-suspend` and `card-unsuspend` change its queue. `card-move` accepts a deck id or name. `card-delete` removes one card and deletes its note only when no other cards remain. `note-delete` removes a note and all of its cards. A note with no cards reports `note has no cards` because there is nothing to delete. `add-note` takes fields in the model's field order.

## Search syntax

`ranki search`, the browser query box, AnkiConnect's `findCards`, and MCP's `find_cards` share one parser:

| Operand | Matches |
| --- | --- |
| `deck:NAME` | Cards in a deck and its children. `*` is a wildcard. |
| `tag:TAG` | Cards whose notes carry the tag. |
| `note:TYPE` | Cards of a note type. |
| `is:new`, `is:learn`, `is:review`, `is:due`, `is:suspended`, `is:buried` | Card state. |
| `prop:due<OP>N` | Days away from today. |
| `prop:ivl<OP>N` | Interval in days. |
| plain text | Note fields. Quotes group words and `*` is a wildcard. |

The browser's search box matches plain text against tags, deck names, and note types too, so typing a tag or a deck name finds its cards. `ranki search`, AnkiConnect's `findCards`, and MCP's `find_cards` match note fields only.

`<OP>` is one of `=`, `!=`, `<`, `<=`, `>`, `>=`.

`prop:due` counts days from today, so `0` is today, `1` is tomorrow, and `-1` is yesterday. It only reads cards in a queue, so new, suspended, and buried cards never match. Review and day-learning cards store a day number. Learning and preview cards store a timestamp, and Anki counts whole days from the next rollover, so a card due later today and a card due early tomorrow both report `0`.

```bash
ranki search 'deck:Languages prop:due<=7 prop:ivl>=21'
```

## Filtered decks

A filtered deck is a saved search that borrows cards from their home decks. Cards
come back when they are studied through, or when the deck is emptied.

```bash
ranki deck-filter create --name "Exam cram" --search "tag:exam" --limit 100 --order due
ranki deck-filter create --name "Preview" --search "deck:Spanish" --limit 20 \
  --order added --no-reschedule --preview-again 60 --preview-hard 600 --preview-good 0
ranki deck-filter show "Exam cram"
ranki deck-filter rebuild "Exam cram"
ranki deck-filter empty "Exam cram"
```

`--search` takes the same syntax as `search`, and an empty search gathers every
card. `--order` is one of `oldest-reviewed-first`, `random`,
`intervals-ascending`, `intervals-descending`, `lapses`, `added`, `due`, or
`reverse-added`. A second search is available with `--second-search`,
`--second-limit`, and `--second-order`. With `--no-reschedule` answers do not
change real scheduling, the three `--preview-*` delays decide when a card comes
back in the session, and a zero delay returns it home. `create` refuses a search
that matches nothing unless `--allow-empty` is given. Deleting a filtered deck
with `deck-remove` returns its cards instead of deleting them.

## Daily limits and the day rollover

```bash
ranki deck-limits Languages::Spanish
ranki deck-limits Languages::Spanish --new 10
ranki deck-limits Languages::Spanish --reviews 120 --json
ranki rollover
ranki rollover --set 4
```

`deck-limits` takes a deck id or name and prints `new_per_day` and `reviews_per_day`. Pass `--new`, `--reviews`, or both to write them first, then print the stored values. Limits are Anki deck options, so they live on the deck's preset and travel with `AnkiWeb` sync and `.apkg` files. A deck that shares a preset with another deck gets its own preset when you set a limit, so the other decks keep theirs. When a deck also stores its own limit, that limit wins, as in Anki, and `deck-limits` reports it.

`rollover` prints the hour at which a new Anki day starts, `0` to `23`. `--set` writes it. The value is collection config, so it also syncs and travels with packages. Limits run from `0` to `9999`, where `0` turns the limit off.

The `[defaults]` table in `config.toml` seeds a collection Ranki creates. It never overwrites a collection that already exists.

```toml
[defaults]
rollover = 4
new_per_day = 20
reviews_per_day = 200
```

## Import, export, and restore

```bash
ranki export notes.apkg
ranki import shared.apkg --update-notes if-newer
ranki export-colpkg backup.colpkg
ranki import backup.colpkg --yes
```

An `.apkg` import merges notes, cards, and media into the active collection. `--update-notes` and `--update-notetypes` accept `if-newer` (the default), `always`, or `never`. Use `--no-scheduling`, `--no-deck-configs`, or `--merge-notetypes` when needed.

Ranki identifies its own packages from package contents, so renaming a file does not turn a merge into a restore. It stages a private copy of the package before reading it, so the archive it classifies is the archive it imports. A detected colpkg requires `--yes` because it replaces the active collection. Restore validates the package, adds media without replacing existing files, and saves the previous collection as `collection.pre-restore.anki2` or a numbered variant next to it. The sync-state invalidation is flushed to disk before the collection is replaced, so an interruption cannot leave a state that uploads the restored collection; when the restore itself fails, the previous sync state is put back, and if putting it back also fails the CLI says so and the next sync asks you to reconcile the collection. Unreadable or unwritable sync state, bad arguments, and package validation failures change nothing and can be corrected and retried. After a restore has committed, do not run it again: check the printed backup path, and expect the next sync to report a conflict until you reconcile it instead of transferring the restored collection.

Every `.apkg` import records the file it read in `ranki-shared.json`, next to the collection, so the deck updates itself when the author publishes a newer copy at that path. The newer package merges the way an import does, except that note text follows `--update-notes if-newer`, and cards you have studied keep their scheduling. Ranki never downloads a deck: you save the package, and the file is the source.

```bash
ranki shared
ranki shared --update
ranki shared --forget
```

`ranki shared` lists the linked packages, and marks one whose file changed since the last apply as `newer file waiting`. Every command that can change the collection applies those newer copies before it runs, and so does opening the window, which shows the result as a toast. `ranki import` is the exception: its own flags decide what happens to note text, so nothing merges behind them. `--update` applies them now, and `--forget` stops watching them. A package that disappears drops its link, a package that fails to apply stays pending for the next run, and a `.colpkg` is never applied as an update because it would replace the collection.

Export writes a checkpoint and refuses to overwrite an existing file unless you pass `--force`. `--no-scheduling`, `--no-deck-configs`, `--no-media`, and `--legacy` control package contents.

## AnkiWeb sync

Sync is off by default. Configure it in `config.toml`:

```toml
[sync]
enabled = true
auto_sync = true
username = "alice"
key_file = "/home/alice/.config/ranki/host-key"
```

On Unix, the key file must not be readable by group or others. You can supply credentials with `RANKI_SYNC_HKEY`, or with `RANKI_SYNC_USERNAME` and `RANKI_SYNC_PASSWORD`. Per-command overrides are `--sync-username USER` and `--sync-hkey-file PATH`.

Global flags override the config for one command: `--sync`, `--no-sync`, `--sync-auto`, and `--no-sync-auto`. `--no-sync` is rejected with `ranki sync`. Auto sync requires both `sync.enabled` and `sync.auto` (`auto_sync` in `config.toml`) and runs at command startup and shutdown for commands that can change the collection. Read-only commands and `ranki sync --status` skip auto sync, as does `mcp`. Auto sync can upload local changes or download remote changes. In the review window it also runs when the window opens and when it comes back after a moment away, so a phone picks up what changed elsewhere while it sat in the background; a return within ten seconds of the last sync is skipped. Shutdown sync is skipped when startup did not settle or the command restored a colpkg. Explicit `ranki sync` can refresh media after a settled collection sync. `--status` only reads remote status and does not refresh media.

```bash
ranki sync --status
ranki sync
ranki sync --full-upload --yes
ranki sync --full-download --yes
```

Full upload and full download replace one side with the other and require `--yes`. A safe sync reports conflicts and retries as errors with a nonzero exit.

## AnkiConnect server

```bash
ranki connect
```

```bash
curl -s http://127.0.0.1:8765/ -H 'Content-Type: application/json' \
  -d '{"action":"version","version":6}'
```

For a free port, run `ranki connect --port 0`. Use the address printed on stderr in place of the URL above.

The server listens on `127.0.0.1:8765` by default. Actions include `deckNames`, `modelNames`, `modelFieldNames`, `addNote`, `findCards`, `cardsInfo`, `answerCards`, `createDeck`, `renameDeck`, `deleteDeck`, `getDeckConfig`, `saveDeckConfig`, `suspend`, `unsuspend`, and `changeDeck`. `getDeckConfig` takes a deck id or `deck` name and returns that deck's deck config object, `Default` included. `saveDeckConfig` writes `new.perDay` and `rev.perDay` on the config, which is the limit every deck using that config starts from. A deck that stores its own limit keeps it, the same precedence `Anki` uses. `AnkiConnect` has no collection config action, so the rollover hour has no action here. The server has no authentication, so keep it on loopback.

## MCP server

`ranki mcp` serves MCP over stdio from the same collection. A client can start it with:

```json
{"mcpServers":{"ranki":{"command":"ranki","args":["mcp"]}}}
```

Tools include `list_decks`, `list_models`, `due_cards`, `find_cards`, `add_note`, `answer_card`, `get_deck_config`, `set_deck_config`, `get_rollover`, `set_rollover`, `import_apkg`, and `export_apkg`. `get_deck_config` and `set_deck_config` take `deck_id` or `deck_name` and report the deck's daily limits. `set_rollover` takes the hour, `0` to `23`. Write tools require `confirm: true`. MCP `import_apkg` and `export_apkg` paths are relative to the collection directory. CLI `import`, `export`, and `export-colpkg` paths resolve from the current working directory.

## Shell completions

```bash
mkdir -p ~/.local/share/bash-completion/completions
ranki completions bash > ~/.local/share/bash-completion/completions/ranki

mkdir -p ~/.config/fish/completions
ranki completions fish > ~/.config/fish/completions/ranki.fish
```

`ranki completions <SHELL>` also supports `zsh`, `elvish`, and `powershell`. It generates a static completion script. `_RANKI_COMPLETE` is a separate dynamic completion protocol.

## Scripting notes

`decks`, `due`, and `show` print tab-separated fields. `search` and `add-note` print ids one per line. Import, export, and sync print short status lines. Text is the default.

The global `--json` flag works before or after the subcommand. `decks`, `due`, `search`, `show`, `card-info`, `models`, `stats`, `deck-limits`, `rollover`, and `answer` print one JSON object. List commands put rows in `decks`, `cards`, or `models`. `card-suspend`, `card-unsuspend`, `card-move`, `card-delete`, and `note-delete` print one JSON status object per line with `--json`. `ranki shared --json` puts links in `sources`, and `--update` reports `updated`, `skipped`, and `dropped`. `ranki import --json` emits one JSON status object either way: an `.apkg` merge reports `notes`, `new`, `updated`, `duplicate`, `conflicting`, `cards`, and `media`, and a colpkg restore reports the media count with the backup path. When that backup path is not valid UTF-8, the status adds `backup_unix_bytes` with the exact path bytes. Other commands keep their text output by default. Errors stay on stderr with a nonzero exit code.

Read commands do not create a collection. On a fresh data directory, run `ranki check` before `decks`, `due`, `search`, `show`, `card-info`, `models`, `stats`, `deck-limits`, or `rollover`. `ranki shared` reads no collection. `answer` also needs an existing collection. `--help`, `--version`, `completions`, and explicit subcommands work in non-interactive use.
