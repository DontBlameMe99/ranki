# Ranki

Ranki is an Anki-compatible flashcard app. Import your Anki collection, review
cards with spaced repetition, and keep your data on your own device. Ranki runs
on Linux, macOS, Windows, and Android.

## Install and run

With [Nix](https://nixos.org/download/) installed:

```bash
nix profile add git+https://github.com/DontBlameMeDev/ranki
ranki
```

Running `ranki` opens the review window. Use `ranki --help` to see all commands, or read [docs/cli.md](docs/cli.md) for storage paths, sync, integrations, and scripting.

Run without installing:

```bash
nix run git+https://github.com/DontBlameMeDev/ranki
```

Build from a checkout:

```bash
nix build .#default
./result/bin/ranki
```

For Android APK build instructions, see [docs/Android-build.md](docs/Android-build.md).

## Home Manager

Add Ranki and Home Manager as flake inputs, both following the same nixpkgs:

```nix
{
  inputs.ranki.url = "git+https://github.com/DontBlameMeDev/ranki";
  inputs.ranki.inputs.nixpkgs.follows = "nixpkgs";
  inputs.home-manager.url = "github:nix-community/home-manager";
  inputs.home-manager.inputs.nixpkgs.follows = "nixpkgs";
}
```

Import the module and enable it:

```nix
{ inputs, ... }:
{
  imports = [ inputs.ranki.homeManagerModules.default ];

  programs.ranki = {
    enable = true;
    settings.ui.theme = "dark";
  };
}
```

```bash
home-manager switch --flake .#user@host
```

The module installs the Ranki package and a desktop entry. It writes
`~/.config/ranki/config.toml` when `settings` is set, and leaves an existing
unmanaged file alone unless `forceConfig = true`. Set `package = null` to use a
`ranki` binary that is already on `PATH`, and `desktopEntry = false` to skip the
launcher.

`settings` is a freeform TOML attribute set written to `config.toml`. This
sample shows every key you would set, with its default:

```toml
[ui]
theme = "system"                  # dark | light | system
font_size = 16.0                  # 8.0 to 40.0
review_batch_size = 20            # 1 to 500
show_keyboard_hints = true
math_syntax = "latex"             # latex | typst
# reduce_motion = true            # omitted follows the desktop animation setting

[scheduler]
desired_retention = 0.9           # 0.7 to 0.99, used for decks without a preset
auto_optimize = true

[study]
leech_enabled = true
again = "1"
hard = "2"
good = "3"
easy = "4"

[sync]
auto_sync = true
key_file = "/run/agenix/anki/sync-key"
# enabled = true                  # inferred from auto_sync or a key file
# username = "you@example.com"
# retries = 2                     # 0 to 5
# backoff_ms = 1000               # up to 10000
```

Leave out a key to keep its default. `ui.math_syntax` sets how math is written in
note fields, and the stored form stays LaTeX either way. A theme or number the
module cannot accept is rejected when you build your configuration, and Ranki
prints a warning and keeps the default for any value it cannot read.

`scheduler.params`, `decay`, `last_optimized`, and `reviews_since` hold FSRS
state written by the auto-optimizer. Leave them out and Ranki trains from your
reviews. Add `params` only to pin a known 17, 19, or 21 weight set.

The answer keys in `[study]` are the shortcuts for each rating. Set one to an
empty string to turn that shortcut off. Anki's Home Manager names work for sync
too:

```nix
programs.ranki.settings.sync = {
  autoSync = true;
  keyFile = config.age.secrets."anki/sync-key".path;
};
```

The module writes those as `auto_sync` and `key_file`. Auto sync needs both: a
usable key file and `auto_sync = true`. An explicit `enabled = false` turns sync
off entirely. A key is one file with owner-only permissions holding one short
printable line. An empty, unreadable, or group or world readable key file
disables auto sync instead of reusing an older key from the sync state.

The window keeps its layout in `ui-state.toml` next to `config.toml`: active
screen, sidebar width, expanded decks, filters, and theme choice. Home Manager
does not manage that file, so switching generations keeps the layout. The
window's Settings screen writes `config.toml` as well, which fails on a file
Home Manager links into the Nix store. Change managed settings in your Home
Manager configuration instead.

## Command line

Ranki also runs as a command line app:

```bash
ranki decks
ranki add-note --model Basic --deck Default --field front --field back
ranki due
ranki show <CARD_ID>
ranki answer <CARD_ID> good
ranki search 'deck:Default'
ranki export backup.apkg
```

Add `--json` to read commands for stable machine-readable output. Deck arguments
accept ids or names. Collection data lives under the XDG data directory; set
`RANKI_DATA_DIR` or pass the global `--data-dir <DIR>` to use another location.
Importing a `.colpkg` replaces the collection after making a backup.

## Review

![Reviewing a card in Ranki](assets/readme-review.gif)

![Decks on a phone-sized screen](assets/readme-phone.png)
