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
