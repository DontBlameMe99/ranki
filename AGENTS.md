# Agent instructions

## Pull requests with code changes

Any pull request that changes code must show the result. When the change is
visible, embed two images in the PR description: a **Before** screenshot and an
**After** screenshot. Label both images so reviewers know which is which.

CI treats every change to a source or workflow file as a code change and fails
the PR when the description has fewer than two embedded images.
Documentation-only PRs are exempt.

## Checks

Run the same checks as CI before finishing UI or storage work:

```bash
nix develop --command cargo test --workspace --all-targets --no-fail-fast
nix develop --command cargo clippy --workspace --all-features --all-targets -- -D warnings
nix develop --command cargo fmt --all -- --check
```

## Visual verification

The UI is a Rune app: the window and the headless renderer draw the same view.
Never open `ranki gui` on the user's Wayland session.

```bash
scripts/visual-check.sh
```

The script builds the app, seeds a temporary collection under `.tmp`, and
renders every screen to PNG with `ranki gui -- --snap` at desktop (1280x800) and
phone (390x844) sizes. Read the printed paths, then remove the temporary
directory.

One screen, one size:

```bash
ranki gui -- --snap .tmp/browse.png --scene browse --size 390x844
```

`--tree out.json` dumps the laid-out element tree with rects, roles, labels and
colors. `--script moves.json` drives pointer and keyboard input. `--settle`
resolves layout callbacks before the capture. Scenes live in
`crates/ui/src/app.rs` (`SCENES`) and seed the state a screen needs.

## Input safety

Never drive Ranki with `ydotool`, `xdotool`, Umbriel input, or any other
system-wide input tool. Headless runs take scripted input (`--script`) and
scenes (`--scene`), so no physical or virtual pointer is needed.
