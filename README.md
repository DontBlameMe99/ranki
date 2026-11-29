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

Running `ranki` opens the review window. Use `ranki --help` to see all commands.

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

## Review

![Reviewing a card in Ranki](assets/readme-review.gif)

![Ranki on a phone-sized screen](assets/readme-phone.png)
