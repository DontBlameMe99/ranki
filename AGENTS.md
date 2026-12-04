# Ranki

Ranki is a minimal, modern Anki-compatible flashcard viewer/editor focused on
performance and ease of use.

## Things Without Compromise

### Performance

Lots of apps have gotten bogged down with bad tech decisions and "slop". We have
not, and we're proud of the performance of Ranki. We regularly audit for
performance regressions, often caused by slow rendering of pages, lists being
hard to render, and more. Make sure all changes are considerate of performance
impact.

## A Note from DontBlameMe

I like ambitious ideas, simple systems, and software that feels obvious. Do not
preserve complexity just because it already exists. Do not introduce machinery
because it looks architecturally impressive. Understand the real constraint,
then fight for the smallest model that makes the correct behavior unsurprising.

Channel both "measure twice, cut once" and "YAGNI". Fight scope creep. Try to
honor the dev's intent in both a minimal and realistic fashion.

The rest of this document is meant to help you navigate the codebase and make
changes effectively. Think of these instructions less as "hard rules", more as
"good defaults". The developer's preferences should be able to override anything
here.

## A Small Glossary

We need to be on the same page with terminology. When communicating, use this
language:

- **You** means the agent reading this file and changing Ranki.
- **We, us, and maintainers** mean DontBlameMe and the people building Ranki.
  These are who you are talking to now.
- **User** means the person using Ranki to manage their Anki decks and
  flashcards.
- **Deck** means a collection of flashcards which the user owns.
- **Flashcard** means a flashcards which the user uses to study.
- **Anki Web** means the Anki Web sync service the user may use to sync their
  flashcards and decks.
- **Apkg** means a Anki-compatible deck format, used for exports and import.
- **Colpkg** means a Anki-compatible collection format, used for exports and
  import.

## Documentation

Read the relevant files only when you need them:

- `docs/*` - These hold only information that is not self-explanatory or
  discoverable in the repository.

### Rules

`docs/` is for humans, not agent memory. Do not create or edit files there
unless the task explicitly asks for it. You may suggest adding something to the
docs if you see value and ask the user to approve.

Never add:

- Notes, summaries, or write-ups of work you did.
- Changelogs, migration notes, or design-decision logs.
- Benchmark results, measurements, or verification notes.
- Anything describing how the code used to behave.

If a fact matters, put it where it can't go stale:

- Invariants and constraints: a code comment next to the code, or a test.
- Why a change was made: the commit message or PR description.

If a behavior change makes an existing doc line wrong, fix or delete that line
in the same change. Never append a section about the change. Do not create new
doc files.

## Ground Rules

- Use the app via CLI/JSON to verify and test your changes.
- Prefer simple approaches and small changes.
- When anything will become public, be it explaining GIFs in PRs or other
  sources of media, **always** use fabricated demo data.

## Visual verification

The UI is a Rune app: the window and the headless renderer draw the same view.
Never open `ranki gui` on the user's session.

```bash
scripts/visual-check.sh
```

The script builds the app, seeds a temporary collection under `.tmp`, and
renders every screen to PNG with `ranki gui -- --snap` at desktop (1280x800) and
phone (390x844) sizes. Read the printed paths, then remove the temporary
directory.

One screen:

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

## Checks

Run the same checks as CI before finishing UI or storage work:

```bash
nix develop --command cargo test --workspace --all-targets --no-fail-fast
nix develop --command cargo clippy --workspace --all-features --all-targets -- -D warnings
nix develop --command cargo fmt --all -- --check
```

## Pull Requests

- Any pull request that changes code must show the result. When the change is
  visible, embed two images in the PR description: a **Before** screenshot and
  an **After** screenshot. Label both images so reviewers know which is which.
- CI treats every change to a source or workflow file as a code change and fails
  the PR when the description has fewer than two embedded images.
  Documentation-only PRs are exempt.
- Motion or timing needs a short video.
- Upload PR evidence to GitHub. Never commit PR-only screenshots or assets such
  as `.github/pr-assets/`.

## Response Rules

Never report a visual change as fixed without a screenshot of that exact state.
