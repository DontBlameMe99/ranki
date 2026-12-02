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
    settings = {
      ui.theme = "dark";
      ui.font_size = 16.0;
      scheduler.desired_retention = 0.9;
    };
  };
}
```

```bash
home-manager switch --flake .#user@host
```

Adding an input does not put `inputs` in the module arguments, so the
configuration that builds the modules passes them:

```nix
homeConfigurations."user@host" =
  inputs.home-manager.lib.homeManagerConfiguration {
    pkgs = inputs.nixpkgs.legacyPackages.x86_64-linux;
    extraSpecialArgs = { inherit inputs; };
    modules = [ ./home.nix ];
  };
```

When Home Manager runs as a NixOS module, pass `home-manager.extraSpecialArgs`
instead.

The module installs the Ranki package and a desktop entry. It writes
`~/.config/ranki/config.toml` when `settings` is set. If that file already exists
with other content, `home-manager switch` stops instead of replacing it. Move it
aside, switch with `home-manager switch -b backup`, or set `forceConfig = true`
to overwrite it. Set `package = null` to use a `ranki` binary that is already on
`PATH`, and `desktopEntry = false` to skip the launcher.

On Linux, Ranki reads the config from `$RANKI_CONFIG_DIR`, then
`$XDG_CONFIG_HOME/ranki`, then `~/.config/ranki`. The module writes under
`xdg.configHome`, which is `~/.config` unless you change it, so a
`$XDG_CONFIG_HOME` exported elsewhere hides the managed file. The collection and
media live in the XDG data directory, which the module leaves alone.

`settings` is a freeform Nix attribute set that the module renders as TOML. Key
names are the ones Ranki reads from `config.toml`, in `snake_case`, and any other
name fails the build, so a typo is caught at `home-manager switch` instead of
becoming a warning at run time.

Values are written in Nix, so a float needs a decimal point:
`settings.ui.font_size = 16.0;`. The generated file holds these keys:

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
# params = []                     # 17, 19, or 21 trained weights
# decay = 0.1542                  # 0.1 to 0.8
# last_optimized = 0
# reviews_since = 0

[study]
leech_enabled = true
again = "1"
hard = "2"
good = "3"
easy = "4"
suspend = "@"
bury = "-"

[defaults]
rollover = 4                      # 0 to 23, the hour a new Anki day starts
new_per_day = 20                  # 0 to 9999
reviews_per_day = 200             # 0 to 9999

[sync]
auto_sync = true
# enabled = true                  # inferred from auto_sync or a key file
# username = "you@example.com"
# key_file = "/run/agenix/anki/sync-key"   # unset by default
# retries = 2                     # 0 to 5
# backoff_ms = 1000               # up to 10000

[backup]
enabled = true
keep = 10                         # 0 to 99 older copies
```

Leave out a key to keep its default. `ui.math_syntax` sets how math is written in
note fields, and the stored form stays LaTeX either way.

`[defaults]` seeds a collection Ranki creates: the rollover hour goes into
collection config and the limits go onto the deck presets. An existing
collection keeps what it stores, because those values are the ones `AnkiWeb`
and `.apkg` files carry. `ranki deck-limits` and `ranki rollover` change them
afterward.

The build checks the theme, the font size, the batch size, the keyboard hints
flag, `math_syntax`, `desired_retention`, `backup.keep`, the `[defaults]`
rollover and limits, and the sync types, so a bad value stops
`home-manager switch`. Other values are read at run time: a retry count above
5, a `decay` outside 0.1 to 0.8, or an answer key over 24 characters passes the
build, then Ranki prints a `ranki: config:` warning and uses the default.

The four commented scheduler keys hold FSRS state written by the auto-optimizer.
Leave them out and Ranki trains from your reviews. Add `params` only to pin a
known weight set. A managed `config.toml` is a read-only link into the Nix store,
so trained parameters cannot be saved back. Set `scheduler.auto_optimize = false`
to skip the work.

The keys in `[study]` are the shortcuts for each rating, for suspending, and
for burying the card on screen: one shortcut per value and at most 24 characters.
`@` and `-` are Anki's defaults for suspend and bury. Set one to an empty string
to turn that shortcut off. `key_file` takes a path, so a secret's path works:

```nix
programs.ranki.settings.sync = {
  auto_sync = true;
  key_file = config.age.secrets."anki/sync-key".path;
};
```

Sync turns on when `auto_sync` is true, or when a key file or username is set and
`auto_sync` is not `false`. `enabled` overrides both: `enabled = false` turns
sync off, and `enabled = true` with `auto_sync = false` leaves syncing to the
`ranki sync` command instead of the window.
Auto sync also needs credentials at run time: a usable key file,
`--sync-hkey-file`, `RANKI_SYNC_HKEY`, `RANKI_SYNC_USERNAME` with
`RANKI_SYNC_PASSWORD`, or the host key a sign-in in the window saved. A key is
one file with owner-only permissions holding one short printable line. An empty,
unreadable, or group or world readable key file disables auto sync instead of
falling back to an older key.

With `[backup]` enabled, every launch writes a copy of the collection before
anything changes it. The newest copy is `ranki_latest.colpkg` beside the
collection, and the copies it replaced are kept as
`ranki_backup_<timestamp>.colpkg`, newest first, up to `keep` of them. A launch
skips the copy when the collection has not changed since the last one. Media is
not included, so a copy costs one collection database. A backup that fails only
prints a `ranki: backup:` warning and startup continues.

The window keeps `ui-state.json` in the cache directory: `$RANKI_CACHE_DIR`,
then the platform default (`$XDG_CACHE_HOME/ranki` or `~/.cache/ranki` on Linux,
`$LOCALAPPDATA/ranki` on Windows, `~/Library/Caches/ranki` on macOS). It holds
window state only: sidebar width, expanded decks, filters, and the Add Card
draft. That is outside the config directory, so Home Manager does not manage it
and switching generations keeps the layout.

Settings are not part of that file. Choosing a theme, an animation preference or
auto sync in the window writes `config.toml` instead, so each setting has one
home. That write fails when `config.toml` is a store link, which is why managed
settings belong in your Home Manager configuration.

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
accept ids or names. Collection data lives under the platform data directory, the
XDG data directory on Linux. Set `RANKI_DATA_DIR` or pass the global
`--data-dir <DIR>` to use another location.
Importing a `.colpkg` replaces the collection after making a backup.

The window covers the same ground: Settings, Export data writes the whole
collection and its media to a `.colpkg` you choose, and Import deck on the Decks
screen reads `.apkg` files or `.csv` note lists. A CSV import previews its first
rows, maps each column onto a note type field, and adds the notes to the deck you
pick.

## AI

`ranki mcp` serves the collection over the Model Context Protocol on stdio, so
an AI client can list decks, find and add notes, and answer cards. It uses the
collection Ranki already opens, creates one when there is none, and needs no
port or extra service.

Claude Code:

```bash
claude mcp add --scope user ranki -- ranki mcp
```

pi:

```bash
pi mcp add ranki -- ranki mcp
```

Any other client that reads an `mcpServers` block:

```json
{"mcpServers":{"ranki":{"command":"ranki","args":["mcp"]}}}
```

Writes need `confirm: true`, so the client asks before it changes the
collection. Global flags work after `mcp`, so a client can pass
`--data-dir <DIR>` in `args` to open another collection, and a launcher that
does not see your shell `PATH` can use the path from `which ranki`. See
[docs/cli.md](docs/cli.md#mcp-server) for the tool list.

## Review

![Reviewing a card in Ranki](assets/readme-review.gif)

![Decks on a phone-sized screen](assets/readme-phone.png)
