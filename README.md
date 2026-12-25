# Ranki

Ranki is an Anki-compatible flashcard app. It runs on Linux, macOS, Windows, and
Android, and it keeps your collection in the standard Anki format on your own
machine.

![Reviewing a card in Ranki](assets/readme-review.gif)

## Install

With [Nix](https://nixos.org/download/) installed:

```bash
nix profile add git+https://knot.dontblameme.dev/dontblameme.dontblameme.dev/ranki
ranki
```

Run it without installing:

```bash
nix run git+https://knot.dontblameme.dev/dontblameme.dontblameme.dev/ranki
```

Build from a checkout:

```bash
nix build .#default
./result/bin/ranki
```

Release archives for Linux, macOS, and Windows are on the
[Tangled tags page](https://tangled.org/dontblameme.dontblameme.dev/ranki/tags).

For Android, open [Add Ranki to Obtainium](https://apps.obtainium.imranr.dev/redirect?r=obtainium://app/%7B%22id%22%3A%22dev.ranki.android%22%2C%22url%22%3A%22https%3A%2F%2Ftangled.org%2Fdontblameme.dontblameme.dev%2Franki%2Ftags%22%2C%22author%22%3A%22tangled.org%22%2C%22name%22%3A%22Ranki%22%2C%22preferredApkIndex%22%3A0%2C%22additionalSettings%22%3A%22%7B%5C%22intermediateLink%5C%22%3A%5B%5D%2C%5C%22customLinkFilterRegex%5C%22%3A%5C%22%5C%5C%5C%5C.apk(%3F!%5C%5C%5C%5C.)%5C%22%2C%5C%22filterByLinkText%5C%22%3Atrue%2C%5C%22matchLinksOutsideATags%5C%22%3Afalse%2C%5C%22skipSort%5C%22%3Afalse%2C%5C%22reverseSort%5C%22%3Afalse%2C%5C%22sortByLastLinkSegment%5C%22%3Afalse%2C%5C%22versionExtractWholePage%5C%22%3Atrue%2C%5C%22defaultPseudoVersioningMethod%5C%22%3A%5C%22APKLinkHash%5C%22%2C%5C%22releaseDateRegEx%5C%22%3A%5C%22%5C%22%2C%5C%22releaseDateMatchGroup%5C%22%3A%5C%22%5C%22%2C%5C%22releaseDateDateFormat%5C%22%3A%5C%22%5C%22%2C%5C%22requestHeader%5C%22%3A%5B%7B%5C%22requestHeader%5C%22%3A%5C%22User-Agent%3A%20Mozilla%2F5.0%20(Linux%3B%20Android%2010%3B%20K)%20AppleWebKit%2F537.36%20(KHTML%2C%20like%20Gecko)%20Chrome%2F114.0.0.0%20Mobile%20Safari%2F537.36%5C%22%7D%5D%2C%5C%22zippedApkFilterRegEx%5C%22%3A%5C%22%5C%22%2C%5C%22versionExtractionRegEx%5C%22%3A%5C%22ranki-(%5C%5C%5C%5Cd%2B%5C%5C%5C%5C.%5C%5C%5C%5Cd%2B%5C%5C%5C%5C.%5C%5C%5C%5Cd%2B)(.*)%5C%5C%5C%5C.apk%5C%22%2C%5C%22matchGroupToUse%5C%22%3A%5C%22%241%5C%22%2C%5C%22versionDetection%5C%22%3Atrue%2C%5C%22releaseDateAsVersion%5C%22%3Afalse%2C%5C%22useVersionCodeAsOSVersion%5C%22%3Afalse%2C%5C%22apkFilterRegEx%5C%22%3A%5C%22%5C%22%2C%5C%22invertAPKFilter%5C%22%3Afalse%2C%5C%22autoApkFilterByArch%5C%22%3Atrue%2C%5C%22minimumUpdateAgeDays%5C%22%3A%5C%22%5C%22%2C%5C%22exemptFromBackgroundUpdates%5C%22%3Afalse%2C%5C%22skipUpdateNotifications%5C%22%3Afalse%2C%5C%22refreshBeforeDownload%5C%22%3Afalse%2C%5C%22detectionDateAsReleaseDate%5C%22%3Afalse%2C%5C%22trackOnly%5C%22%3Afalse%2C%5C%22appName%5C%22%3A%5C%22Ranki%5C%22%2C%5C%22appAuthor%5C%22%3A%5C%22DontBlameMe%5C%22%2C%5C%22installerMode%5C%22%3A%5C%22%5C%22%2C%5C%22shizukuPretendToBeGooglePlay%5C%22%3Afalse%2C%5C%22allowInsecure%5C%22%3Afalse%2C%5C%22allowedSigningCertHashes%5C%22%3A%5C%22%5C%22%2C%5C%22about%5C%22%3A%5C%22%5C%22%2C%5C%22updateHealthStaleRelease%5C%22%3A%5C%22%5C%22%2C%5C%22updateHealthStaleVersion%5C%22%3A%5C%22%5C%22%2C%5C%22updateHealthFailedChecks%5C%22%3A%5C%22%5C%22%2C%5C%22updateHealthArchived%5C%22%3A%5C%22%5C%22%2C%5C%22updateHealthFilteredReleases%5C%22%3A%5C%22%5C%22%7D%22%2C%22overrideSource%22%3A%22HTML%22%7D), or download the APK from the same tags page.

![Decks on a phone-sized screen](assets/readme-phone.png)

## Binary cache

The flake package for `x86_64-linux` is prebuilt on Cachix at
<https://ranki.cachix.org>. Add the cache once and installs download the
built package instead of compiling it. Only Nix settings at the top level
are honored, so this step is yours to make, in your own configuration.

On NixOS:

```nix
nix.settings.extra-substituters = ["https://ranki.cachix.org"];
nix.settings.extra-trusted-public-keys = [
  "ranki.cachix.org-1:HdY7BA6Tc2OMjMlsT/G37gVMOcPPCdRNs5FDX+SRP5k="
];
```

Elsewhere, in `/etc/nix/nix.conf`:

```ini
extra-substituters = https://ranki.cachix.org
extra-trusted-public-keys = ranki.cachix.org-1:HdY7BA6Tc2OMjMlsT/G37gVMOcPPCdRNs5FDX+SRP5k=
```

The release workflow builds and pushes each tagged release to the cache before
publishing it. Flake inputs follow the default branch; pin a release by
appending its tag to the input URL, for example `?ref=refs/tags/v0.3.37`.
To update, run `nix flake update ranki` in your own flake and then rebuild
however you normally do, for example with `nixos-rebuild switch` or
`home-manager switch`. The cache holds `x86_64-linux` builds for now. Other
systems build from source or use the release archives.

## Coming from Anki

Ranki reads the Anki collection format, so an imported collection keeps its
decks, notes, note types, presets, review history, and media.

To move a collection over, run:

```bash
ranki import backup.colpkg --yes
```

A `.colpkg` replaces the collection, and Ranki backs up the old one first.

To add to the collection you have, use Import deck on the Decks screen with an
`.apkg` or `.csv` file, or run `ranki import`.

To sync with AnkiWeb, sign in from Settings. Ranki uses the same account and the
same collection format, so Anki and Ranki can take turns on it.

Anki add-ons do not carry over.

## New to flashcards

A deck holds notes. A note is one fact, split into fields, and its note type
decides the cards made from it. The Basic type takes a front and a back, so one
note makes one card.

1. On the Decks tab, create a deck.
2. On the Add tab, write the note.
3. Press Study on the deck to review what is due.

While reviewing, `1` to `4` answer Again, Hard, Good, or Easy. `Space` shows the
answer. `@` suspends a card and `-` buries it until tomorrow. Settings changes
those keys, along with the theme, animations, leech handling, and backups. Daily
limits are per deck, in the deck options.

Ranki schedules with FSRS and fits the parameters to your own review history.

## Your data

The collection, media, and sync state live in the data directory:

- Linux: `~/.local/share/ranki`
- macOS: `~/Library/Application Support/ranki`
- Windows: `%LOCALAPPDATA%\ranki`
- Android: `/data/user/0/<package>/files/ranki`, inside the app's private folder

Pass `--data-dir <DIR>` or set `RANKI_DATA_DIR` to use another location.

Before a launch changes the collection, Ranki copies it to `ranki_latest.colpkg`
beside it and keeps the older `ranki_backup_<timestamp>.colpkg` copies. Backup is
on by default, in the Export data card in Settings. `Include media` adds the
collection's media files to those copies. Android has no folder to rotate copies
into, so the card there only exports, to a file the system file picker names.

Settings live in `config.toml` in the config directory, `~/.config/ranki` on
Linux. The window writes this file when you change a setting, and you can edit it
by hand. A few keys:

```toml
[ui]
theme = "system"           # dark | light | system

[scheduler]
desired_retention = 0.9

[defaults]
rollover = 4               # hour a new Anki day starts
new_per_day = 20
reviews_per_day = 200

[backup]
enabled = true
include_media = false
keep = 10
```

Anything you leave out keeps its default.

## Home Manager

Add Ranki as a flake input:

```nix
{
  inputs.ranki.url = "github:DontBlameMe99/ranki";
}
```
Pin a release by appending `/<tag>` to the input URL.

Do not add `inputs.ranki.inputs.nixpkgs.follows`, and do not follow crane or
rust-overlay either. A followed input builds a different derivation than CI
built, so the cache misses and Ranki compiles locally.
Then import the module and set what you want:

```nix
{ inputs, ... }:
{
  imports = [ inputs.ranki.homeManagerModules.default ];

  programs.ranki = {
    enable = true;
    settings = {
      ui.theme = "dark";
      scheduler.desired_retention = 0.9;
    };
  };
}
```

The snippet reads `inputs`, so the module arguments need them. Pass
`extraSpecialArgs = { inherit inputs; };` to `homeManagerConfiguration`, or set
`home-manager.extraSpecialArgs` when Home Manager runs as a NixOS module.

The module installs the package and a desktop entry, and writes
`~/.config/ranki/config.toml` from `settings`. That file becomes a link into the
Nix store, so change settings in Nix rather than in the window, and the trained
scheduler parameters cannot be saved back. Set
`scheduler.auto_optimize = false` in a managed config to skip that work.
`home-manager switch` refuses to replace a `config.toml` it did not write. Use
`-b backup` to keep the old file or `forceConfig = true` to replace it. Set
`package = null` to use the `ranki` on `PATH`, and `desktopEntry = false` to
skip the launcher.

## Command line

```bash
ranki decks
ranki add-note --model Basic --deck Default --field front --field back
ranki due
ranki answer <CARD_ID> good
```

Add `--json` for machine-readable output. `ranki --help` lists every command,
and the docs cover [the CLI](docs/cli.md), [search](docs/search.md),
[import and export](docs/import-export.md), and [sync](docs/sync.md).

`ranki mcp` serves the collection over the Model Context Protocol, so an AI
client can read decks and cards, add notes, and answer cards. Writes ask for
confirmation. For Claude Code:

```bash
claude mcp add --scope user ranki -- ranki mcp
```

Other clients take `{"mcpServers":{"ranki":{"command":"ranki","args":["mcp"]}}}`.
See [docs/mcp.md](docs/mcp.md) for the setup and the tool list.

## License

Ranki is released under the GPL-3.0-or-later. See [LICENSE](LICENSE).
