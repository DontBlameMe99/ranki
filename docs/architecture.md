# Ranki architecture

Ranki is a Rust reimplementation of Anki. It uses Anki's SQLite collection schema, so
an exported package opens in Anki and an Anki package imports into Ranki's own
collection.

## Crates

- `crates/model` (`ranki-model`): shared data types, Anki numeric codes, `Store`
  trait and `StoreError`. Owned by the orchestrator. Do not edit from worktrees.
- `crates/core` (`ranki-core`): the Anki-compatible FSRS scheduler and
  deck presets. Depends only on `ranki-model`.
- `crates/storage` (`ranki-storage`): SQLite collection access. Implements
  `ranki_model::Store` against Anki's `col`, `notes`, `cards`, `revlog` and
  `graves` tables.
- `crates/format` (`ranki-format`): `.apkg` import/export and media mapping.
- `crates/sync` (`ranki-sync`): AnkiWeb v11 sync client.
- `crates/ui` (`ranki-ui`): the window, built with Rune (`rune` and `rune-kit`).
  One view draws desktop and phone widths: decks, review, add card, browse,
  statistics, settings, and sync. `app.rs` owns the root state, the screen
  routing, the keyboard map, and the shell (`nav.rs`). Each screen owns its
  state and handlers in its own module. `theme.rs` holds the Catppuccin palette
  and layout tokens, `components.rs` the shared widgets, `icons.rs` the SVG
  icon set, and `card_view/` parses and draws card bodies.
- `crates/bench` (`ranki-bench`): headless benchmark harness. The GUI workloads
  drive the Rune runtime with no window.
- `crates/bin` (`ranki`): CLI, AnkiConnect-compatible JSON-RPC server, and the
  Android/iOS library entry points.

## Storage layout

`DataPaths` in `crates/model` owns Ranki's storage layout: `collection.anki2`,
`collection.media/`, and `ranki-sync.json` under one app data directory. Desktop
builds resolve that directory from `RANKI_DATA_DIR`, `XDG_DATA_HOME/ranki`, or
`~/.local/share/ranki`. CLI, GUI, sync, AnkiConnect, and MCP all use these paths.
Ranki does not discover or open a local Anki profile. The only other source of
collection data is AnkiWeb, when sync is enabled. Package import and export move data
between apps.

That directory is the portability seam. A platform entry point supplies the
app data and config directories through `RANKI_DATA_DIR` and
`RANKI_CONFIG_DIR`, or by constructing `DataPaths` directly. Building `ranki`
with `--no-default-features --features cli` leaves the window out of the CLI.
Android builds use `--no-default-features` and enter through the library's
`android_main` symbol, which Rune's Kotlin host calls.

## Contract

The `Store` trait in `crates/model/src/lib.rs` is the boundary between layers.
Implementations may add convenience methods in their own crate but must keep
the trait signatures intact. `ReviewDecision` carries the final card state and
its log entry; storage persists both atomically.

Timestamps: `notes.modified` and `cards.modified` are Unix seconds;
`revlog.time` is milliseconds; `revlog.id` is milliseconds. A review card's
`due` is a day number, a learning card's `due` is Unix milliseconds, and a new
card's `due` is a queue position.

## Development

- Toolchain: `nix develop --command cargo test --workspace --all-targets --no-fail-fast`.
- Lints come from the workspace; code must pass `nix develop --command cargo clippy --workspace --all-features --all-targets -- -D warnings` and `nix develop --command cargo fmt --all -- --check`.
- Keep dependencies in the crate's own `Cargo.toml`; do not edit the workspace
  manifest from a worktree.
