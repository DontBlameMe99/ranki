# Ranki UI

The window is a Rune app: `rune` draws it, `rune-kit` supplies the inputs,
dialogs, menus, toasts and select controls, and the keyboard, layout, animation
and image plumbing comes from Rune rather than from Ranki. One view draws every
width, from a 320 pt phone to a full desktop window, on Linux, macOS, Windows,
Android and iOS.

`crates/bin` calls `ranki_ui::run` with the store, the resolved settings, and a
settings saver. `crates/ui/src/lib.rs` builds the `AppSpec` (title, size, min
size, fonts, scenes, `poll`, `on_key`) and `App::init`, which hands the launched
state to Rune.

## Files

| File | Holds |
| --- | --- |
| `app.rs` | Root `State`, the shell (`view`), the keyboard map (`on_key`), the action dispatcher, `poll`, scenes, toasts and dialogs state |
| `nav.rs` | Sidebar rail, phone tab bar, help sheet, the bottom-right toast stack, confirmation dialog |
| `decks.rs` | Decks screen, deck table, deck menus, create/rename/remove/import |
| `deck_options.rs` | Per-deck options dialog: daily limits, learning steps, FSRS retention, copy preset |
| `review.rs` | Study session, stage, progress, ratings, undo, summary |
| `add_card.rs` | New/edit card form, tags, formatting, preview, image occlusion |
| `browse.rs` | Card table, search, detail panel, card menu |
| `statistics.rs` | Counters, heatmap, forecast, history, card counts |
| `settings.rs` | Appearance and motion settings, embeds the sync panel |
| `sync.rs` | AnkiWeb sign-in, sync, media progress, conflicts |
| `card_view.rs`, `card_view/markup.rs`, `card_view/math.rs` | Anki templates, markup, code, math, media and occlusion masks rendered to elements |
| `theme.rs` | Catppuccin palette, contrast helpers, spacing, type and motion tokens |
| `components.rs` | Shared widgets: buttons, panels, keycaps, icon tiles, the kit theme |
| `icons.rs` | The SVG icon set |
| `bench.rs` | `BenchApp`, the headless frame driver for `ranki-bench` |

## State

One root `State` owns the store, the settings, the shared caches (`decks`,
`models`, `collection_modified`, the image cache, the rendered card cache) and
one state struct per screen. Rune's view signature is read-only:

```rust
fn view(state: &State, cx: &mut Cx<State>) -> El;
```

A view may read anything and must not mutate application state. Everything that
changes state happens in a handler, which gets `&mut State`:

- `on_press`, `on_press_tx`, `on_edit`, `on_change`, `on_layout_tx`, `on_key`.
- `app::on_key` maps keys to `app::UiAction` and `app::dispatch` routes each
  action to the screen that owns it (`review::handle`, `decks::handle`, ...).
- Screen handlers call `crate::app::dispatch` for shared actions (navigate,
  theme, help) and call each other's public entry points for cross-screen work
  (`crate::review::start`, `crate::add_card::edit_note`, ...).

Data that is expensive or needs the store is computed in `refresh`/`handle` and
cached in the screen's state; the view only lays out what is already there.
Timers store a deadline in state, arm it with `Tx::wake_at`, and act on it in
`poll` or the screen's hook. The clock is `state.clock`, which `poll` refreshes
from Rune's frame clock, so headless runs are deterministic.

## Theming

`theme.rs` holds the two Catppuccin palettes as `Palette` (base, mantle, crust,
surface0/1, text, subtext, overlay, mauve, red, peach, green, blue, teal), the
semantic helpers (`alpha`, `blend`, `accent_hover`, `rating_fill`,
`queue_color`, `Style::ink`, ...), and the layout tokens (`SPACE_*`,
`BUTTON_*`, `NAV_*`, `MOBILE_*`, `PAGE_*`, `STAGE_*`). The theme resolves from
the configured choice (`dark`, `light`, `system`) against
`Cx::system_dark()`, which the root view copies into the state every frame.

`components::kit` maps the palette onto `rune_kit::Kit` for the kit widgets.
Views read colors from `state.colors()` and never hardcode one.

## Responsive layout

`theme::is_mobile_width(state.width)` decides the shell: below 640 pt the
sidebar rail becomes a five-tab bottom bar and the screens stack their panels in
one scrolling column. Above it, the rail is 232 pt wide (72 to 280 pt when
dragged, icon-only under 840 pt) and screens use two-column layouts. Focused
text fields scroll above the soft keyboard through Rune's own inset handling.

## Card rendering

`card_view.rs` parses Anki's template language (`{{Field}}`, conditionals,
`FrontSide`, filters, cloze stripping for image occlusion), turns field markup
into text runs, code blocks, media references, math segments and occlusion
masks, and renders the LaTeX through the existing `latex-rust` raster. Rendered
bodies are cached in `State::cards` and images come from `State::images`
(`rune::ImageCache`), so the view only draws prepared data.

## Visual verification

```bash
scripts/visual-check.sh
```

The script builds the binary, seeds a temporary collection under `.tmp`, and
renders every scene to PNG with `ranki gui -- --snap ... --scene ...` at
1280x800 and 390x844. Scenes are declared in `app.rs` (`SCENES`) and seed the
state a screen needs.

```bash
ranki gui -- --snap .tmp/browse.png --scene browse --size 390x844
ranki gui -- --tree .tmp/tree.json --scene decks
ranki gui -- --script .tmp/taps.json --out .tmp/frames --scene answer
```

`--tree` writes the laid-out element tree with rects, roles, labels, colors and
text styles. `--script` drives pointer and keyboard input and can capture frames
or a video. `--settle` resolves pending layout callbacks before capturing.
