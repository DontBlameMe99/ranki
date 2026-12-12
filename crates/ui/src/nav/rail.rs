//! The desktop navigation rail: its resizable width and its destinations.

use crate::components::Tip;
use crate::theme::Pad;
use crate::theme::Space;
use std::{cell::RefCell, collections::HashMap};

use rune::{
    Curve, Cx, Drag, El, Icon, Phase, ScrollSpec, Spring, TextEdit, TextStyle,
    Tween, Tx, col, el, row, text,
};
use rune_kit::{ScrollBar, ScrollBarStyle};

use crate::{
    app::{
        Action, State as AppState, UiAction, View, dispatch, keymap,
        keymap::Capture,
    },
    brand::RAI,
    components::{self, pressable},
    icons,
    sync::rail_status,
    theme::{self, Bordered, Rounding},
};

type ProgressCache = RefCell<HashMap<u64, Tween<[f32; 4]>>>;

const RAIL_ICON_SIZE: f32 = 18.0;

/// The glyph column's left edge in the full rail: the rail's own padding and
/// the row's.
const RAIL_ICON_LEFT: f32 = Space::RELATED.px() * 2.0;
/// Where the glyph column sits while the rail is full.
const RAIL_ICON_CENTER: f32 = RAIL_ICON_LEFT + RAIL_ICON_SIZE * 0.5;
/// Where the wordmark sits while the rail is full: the rail's padding, the
/// header's, and half the mark.
const RAIL_MARK_CENTER: f32 = Space::RELATED.px()
    + Space::GROUP.px()
    + f32::midpoint(theme::BUTTON_HEIGHT, Space::INLINE.px());

/// A rail width or content progress on its way to a target. The rail steps it
/// each frame, so the page beside it reads the same number.
#[derive(Clone, Copy)]
struct Moving {
    from: f32,
    target: f32,
    started: f64,
    curve: Curve,
}

impl Moving {
    #[expect(
        clippy::too_many_arguments,
        reason = "a move needs its start, its end, the clock, and its curve"
    )]
    const fn new(from: f32, target: f32, now: f64, curve: Curve) -> Self {
        Self {
            from,
            target,
            started: now,
            curve,
        }
    }

    /// Where this move draws at `now`.
    fn sample(&self, now: f64) -> f32 {
        let duration = f64::from(self.curve.logical_duration());
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a rail glide lasts a fraction of a second"
        )]
        let t = ((now - self.started) / duration.max(f64::MIN_POSITIVE))
            .clamp(0.0, 1.0) as f32;
        let moved = match self.curve {
            Curve::Tween { easing, .. } => easing.eval(t),
            Curve::Spring(_)
            | Curve::Decay(_)
            | Curve::Instant
            | Curve::Hermite { .. } => t,
        };
        self.from + (self.target - self.from) * moved
    }

    fn landed(&self, now: f64) -> bool {
        now - self.started >= f64::from(self.curve.logical_duration())
    }
}

/// Interaction colors for a rail destination.
pub(super) fn nav_shades(
    colors: theme::Palette,
    selected: bool,
) -> components::Shades {
    components::Shades {
        border: theme::alpha(colors.text, 0.0),
        fill: if selected {
            theme::alpha(colors.mauve, 0.16)
        } else {
            theme::alpha(colors.text, 0.0)
        },
        ink: if selected {
            colors.mauve
        } else {
            colors.subtext
        },
        hover: colors.surface0,
        press: colors.surface1,
        focus: colors.mauve,
    }
}

/// Interaction colors for the Add entry, whose active state fills the row.
fn add_shades(
    colors: theme::Palette,
    theme_kind: theme::Theme,
    active: bool,
) -> components::Shades {
    components::Shades {
        border: theme::alpha(colors.text, 0.0),
        fill: if active {
            colors.mauve
        } else {
            theme::alpha(colors.text, 0.0)
        },
        ink: if active {
            theme::accent_ink(theme_kind)
        } else {
            colors.subtext
        },
        hover: if active {
            theme::accent_hover(theme_kind)
        } else {
            colors.surface0
        },
        press: if active {
            theme::accent_press(theme_kind)
        } else {
            colors.surface1
        },
        focus: colors.mauve,
    }
}
/// One step of the rail's content. A rail with no room for its words shows
/// the glyph column centred; a full rail shows it beside the words.
#[derive(Clone, Copy)]
struct Fold {
    words: f32,
    keys: f32,
    compact: bool,
    glyphs: f32,
    mark: f32,
}

/// How far the words fade before the glyph column takes the middle: it moves
/// only once they no longer read, so it never crosses them.
const GLYPHS_LEAD: f32 = 0.25;

impl Fold {
    /// `words` is 0 while the rail is icon-only and 1 while it shows its labels.
    fn new(width: f32, words: f32) -> Self {
        let iconless = ((GLYPHS_LEAD - words) / GLYPHS_LEAD).clamp(0.0, 1.0);
        Self {
            words,
            // Keycaps leave before the glyphs move, so the middle never cuts
            // one off at the rail's edge.
            keys: ((words - GLYPHS_LEAD) / (1.0 - GLYPHS_LEAD)).clamp(0.0, 1.0),
            compact: words <= 0.0,
            glyphs: iconless * (width * 0.5 - RAIL_ICON_CENTER),
            mark: iconless * (width * 0.5 - RAIL_MARK_CENTER),
        }
    }
}

/// Words fade only while the rail has room for them, so they never cross their
/// icons or run into the closing edge.
#[expect(
    clippy::too_many_arguments,
    reason = "a word needs its element, key, the rail's fold, and its own opacity"
)]
fn rail_word(word: El, key: impl Into<String>, fold: Fold, alpha: f32) -> El {
    let faded = word.key(key).opacity(alpha);
    if fold.compact {
        faded.a11y_hidden().inert()
    } else {
        faded
    }
}

fn rail_icon(icon: El, key: impl Into<String>) -> El {
    icon.key(key)
}

/// The rail's own state: its collapse, the phone sheet, and the shortcut row.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the drag flag and the More sheet are independent"
)]
pub struct State {
    /// The width the rail draws at, remembered between runs.
    pub width: Option<f32>,
    pub dragging: bool,
    expanded_width: Option<f32>,
    /// The width on its way to a target.
    glide: Option<Moving>,
    /// The words on their way in or out.
    fade: Option<Moving>,
    /// The content progress a phase holds. `None` reads it from the width.
    held: Option<f32>,
    /// The width the rail takes once its words are gone.
    pending_width: Option<f32>,
    /// Whether the phone's More sheet is up.
    pub more_open: bool,
    /// The shortcut row listening for its new key.
    pub help_capture: Option<Capture>,
    /// The sequence a touch device types into a listening row.
    pub help_draft: TextEdit,
    /// One countdown handle per visible toast, keyed by its sequence number.
    pub(super) progress: ProgressCache,
}

impl Default for State {
    fn default() -> Self {
        Self {
            width: None,
            dragging: false,
            expanded_width: None,
            glide: None,
            fade: None,
            held: None,
            pending_width: None,
            more_open: false,
            help_capture: None,
            help_draft: TextEdit::new(String::new()),
            progress: RefCell::new(HashMap::new()),
        }
    }
}

impl State {
    /// The width the rail draws at now: its saved width, or where a collapse
    /// has reached. Phone widths show no rail.
    #[must_use]
    pub(crate) fn width(&self, state: &AppState) -> f32 {
        let width = theme::nav_width(
            self.width
                .or(state.options.ui_state.nav_width)
                .unwrap_or(theme::NAV_WIDTH),
        );
        theme::visible_nav_width(state.width, width)
    }

    /// How much of the words the rail shows. A fade owns it while one runs,
    /// a phase holds it while the rail moves, and a rail at rest reads it from
    /// its width: full width means words, anything narrower centres the glyphs.
    fn words_at(&self, width: f32, now: f64) -> f32 {
        if let Some(fade) = &self.fade {
            return fade.sample(now);
        }
        self.held
            .unwrap_or(if width >= theme::NAV_WIDTH { 1.0 } else { 0.0 })
    }

    #[must_use]
    pub(super) fn compact(&self, state: &AppState) -> bool {
        self.words_at(self.width(state), state.clock) <= 0.0
    }

    /// Whether a collapse or expand is still moving.
    #[must_use]
    pub(crate) const fn moving(&self) -> bool {
        self.glide.is_some()
    }

    /// Steps a running width move or word fade, landing it on its last frame.
    pub(crate) fn poll(&mut self, now: f64, animations: bool) -> bool {
        if !animations {
            return self.land();
        }
        let mut changed = self.step_fade(now);
        changed |= self.step_glide(now);
        changed
    }

    /// Lands every move at once, for a window with animations off.
    const fn land(&mut self) -> bool {
        let changed = self.glide.is_some() || self.fade.is_some();
        let _ = self.fade.take();
        if let Some(target) = self.pending_width.take() {
            self.width = Some(target);
        }
        if let Some(glide) = self.glide.take() {
            self.width = Some(glide.target);
        }
        if changed {
            self.held = None;
        }
        changed
    }

    fn step_fade(&mut self, now: f64) -> bool {
        let Some(fade) = self.fade else {
            return false;
        };
        let landed = fade.landed(now);
        self.held = Some(if landed {
            fade.target
        } else {
            fade.sample(now)
        });
        if !landed {
            return true;
        }
        self.fade = None;
        if let Some(target) = self.pending_width.take() {
            let from = self.width.unwrap_or(target);
            self.held = Some(0.0);
            self.glide = Some(Moving {
                from,
                target,
                started: fade.started
                    + f64::from(fade.curve.logical_duration()),
                curve: ranki_motion::animations().rail.curve,
            });
        } else if self.glide.is_none() {
            self.held = None;
        }
        true
    }

    fn step_glide(&mut self, now: f64) -> bool {
        let Some(glide) = self.glide else {
            return false;
        };
        let landed = glide.landed(now);
        let width = if landed {
            glide.target
        } else {
            glide.sample(now)
        };
        self.width = Some(width);
        // The words come back once the opening rail has room for them.
        if self.fade.is_none()
            && self.held == Some(0.0)
            && glide.target >= theme::NAV_WIDTH
            && width >= theme::NAV_WIDTH
        {
            self.fade = Some(Moving::new(
                0.0,
                1.0,
                now,
                ranki_motion::animations().rail_text.curve,
            ));
        }
        if !landed {
            return true;
        }
        self.glide = None;
        if self.fade.is_none() {
            self.held = None;
        }
        true
    }

    pub fn rail(&self, state: &AppState, _cx: &Cx<AppState>) -> El {
        let colors = state.colors();
        let width = self.width(state);
        let fold = Fold::new(width, self.words_at(width, state.clock));
        let auto_compact = state.width < theme::NAV_AUTO_COMPACT_WIDTH;
        let mut rows = col()
            .key("nav-rows")
            .w_full()
            .gap_by(Space::GROUP)
            .child(rail_header(state, fold))
            .child(add_entry(state, fold))
            .child(el().h(Space::RELATED.px()));

        for item in NAV_ITEMS {
            rows = rows.child(rail_item(state, item, fold));
        }

        // A short window scrolls the destinations instead of clipping the two
        // rows pinned under them.
        let rail = col()
            .key("nav-rail")
            .w(width)
            .h_full()
            .gap_by(Space::GROUP)
            .fill(colors.crust)
            .pad_t(Space::SECTION)
            .pad_x(Space::RELATED)
            .pad_b(Space::SECTION)
            .motion(Spring::NONE)
            .child(
                rows.grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec::default())
                    .scroll_bar_styled(ScrollBarStyle::from_kit(&state.kit())),
            )
            .child(rail_status(state, fold.compact))
            .child(rail_item(state, SHORTCUTS, fold))
            .child(rail_item(state, SETTINGS, fold));
        if auto_compact {
            rail
        } else {
            rail.child(self.divider(state, colors))
        }
    }

    fn divider(&self, state: &AppState, colors: theme::Palette) -> El {
        let collapsed = self.compact(state);
        let label = if collapsed {
            "Expand navigation"
        } else {
            "Collapse navigation"
        };
        let click = if collapsed { "Expand" } else { "Collapse" };
        el().key("nav-divider")
            .pin(None, Some(0.0), Some(0.0), None)
            .w(theme::NAV_DIVIDER_WIDTH)
            .h_full()
            .fill(theme::alpha(colors.text, 0.0))
            .hover_fill(theme::alpha(colors.mauve, 0.6))
            .cursor(rune::Cursor::ResizeColumn)
            .role("button")
            .label(label)
            .tip_rows([click, "Drag to resize"])
            .on_press(toggle_nav)
            .on_drag(drag_nav)
    }
}

/// Pointer travel that turns a press on the divider into a resize instead of a click.
const NAV_CLICK_SLOP: f32 = 4.0;

fn drag_nav(state: &mut AppState, drag: &mut Drag, _tx: &mut Tx) {
    match drag.phase {
        Phase::Down => {
            drag.data = state.nav.width(state);
            if drag.data > theme::NAV_WIDTH_MIN {
                state.nav.expanded_width = Some(drag.data);
            }
            state.nav.dragging = true;
        }
        Phase::Move => {
            if drag.dx.abs() > NAV_CLICK_SLOP {
                set_nav_width(state, drag.data + drag.dx);
            }
        }
        Phase::Up => end_nav_drag(state, drag),
    }
}

fn set_nav_width(state: &mut AppState, requested: f32) {
    let width = theme::nav_width(requested);
    let now = state.clock;
    let before = state.nav.width(state);
    let words = state.nav.words_at(before, now);
    let want = if width >= theme::NAV_WIDTH { 1.0 } else { 0.0 };
    let heading = state
        .nav
        .fade
        .map_or_else(|| f32::from(words >= 0.5), |fade| fade.target);
    // Crossing the full width starts the words once: a slow drag through it
    // keeps one fade running instead of restarting it on every pointer event.
    if state.animations() && (heading - want).abs() > f32::EPSILON {
        state.nav.fade = Some(Moving::new(
            words,
            want,
            now,
            ranki_motion::animations().rail_text.curve,
        ));
    }
    state.nav.width = Some(width);
    state.nav.glide = None;
    state.nav.pending_width = None;
    state.options.ui_state.nav_width = Some(width.round());
}

fn end_nav_drag(state: &mut AppState, drag: &Drag) {
    state.nav.dragging = false;
    if drag.cancelled() {
        set_nav_width(state, drag.data);
    } else if (state.nav.width(state) - drag.data).abs() > f32::EPSILON {
        state.persist_ui();
    }
}

fn toggle_nav(state: &mut AppState) {
    let current = state.nav.width(state);
    let target = if current > theme::NAV_WIDTH_MIN {
        state.nav.expanded_width = Some(current);
        theme::NAV_WIDTH_MIN
    } else {
        state.nav.expanded_width.unwrap_or(theme::NAV_WIDTH)
    };
    let now = state.clock;
    let animations = state.animations();
    let words = state.nav.words_at(current, now);
    state.nav.width = Some(current);
    state.nav.glide = None;
    state.nav.fade = None;
    state.nav.pending_width = None;
    if animations && target < current && words > 0.0 {
        // Put the words away while the rail still has room for them, then
        // close around the glyphs it leaves behind.
        state.nav.held = Some(words);
        state.nav.pending_width = Some(target);
        state.nav.fade = Some(Moving::new(
            words,
            0.0,
            now,
            ranki_motion::animations().rail_text.curve,
        ));
    } else if animations && (current - target).abs() >= 0.5 {
        state.nav.held = Some(0.0);
        state.nav.glide = Some(Moving::new(
            current,
            target,
            now,
            ranki_motion::animations().rail.curve,
        ));
    } else {
        state.nav.width = Some(target);
        state.nav.held = None;
    }
    state.options.ui_state.nav_width = Some(target.round());
    state.persist_ui();
}
struct RailItem {
    label: &'static str,
    glyph: &'static Icon,
    shortcut: Action,
    /// The screen the row reads as the current one, for rows that open a
    /// screen rather than a dialog.
    view: Option<View>,
    action: UiAction,
}

const SHORTCUTS: RailItem = RailItem {
    label: "Shortcuts",
    glyph: &icons::KEYBOARD,
    shortcut: Action::Shortcuts,
    view: None,
    action: UiAction::ToggleHelp,
};

const SETTINGS: RailItem = RailItem {
    label: "Settings",
    glyph: &icons::SETTINGS,
    shortcut: Action::Settings,
    view: Some(View::Settings),
    action: UiAction::OpenSettings,
};

const NAV_ITEMS: [RailItem; 5] = [
    RailItem {
        label: "Decks",
        glyph: &icons::GRID,
        shortcut: Action::Decks,
        view: Some(View::Decks),
        action: UiAction::OpenDecks,
    },
    RailItem {
        label: "Browse",
        glyph: &icons::BOOK,
        shortcut: Action::Browse,
        view: Some(View::Browse),
        action: UiAction::OpenBrowse,
    },
    RailItem {
        label: "Note types",
        glyph: &icons::DECK_LAYERS,
        shortcut: Action::NoteTypes,
        view: Some(View::NoteTypes),
        action: UiAction::OpenNoteTypes,
    },
    RailItem {
        label: "Tags",
        glyph: &icons::TAG_THIN,
        shortcut: Action::Tags,
        view: Some(View::Tags),
        action: UiAction::OpenTags,
    },
    RailItem {
        label: "Statistics",
        glyph: &icons::CHART,
        shortcut: Action::Statistics,
        view: Some(View::Statistics),
        action: UiAction::OpenStatistics,
    },
];
/// The Ranki wordmark, drawn from the bundled SVG.
fn brand_mark(state: &AppState, size: f32) -> El {
    let Some(images) = state.images.as_ref() else {
        return row().w(size).h(size);
    };
    let image = images.svg(RAI.as_bytes(), size, 1.0);
    row()
        .w(size)
        .h(size)
        .pixels_fit(&image.pixels().clone(), rune::SurfaceFit::Fit)
}

fn rail_header(state: &AppState, fold: Fold) -> El {
    let colors = state.colors();
    let mark_size = theme::BUTTON_HEIGHT + Space::INLINE.px();
    let mut mark = row()
        .w(mark_size)
        .h(mark_size)
        .margin_b(Space::INLINE)
        .items_center()
        .justify_center()
        .key("nav-mark");
    if fold.compact {
        mark = mark.tip("Ranki");
    }
    let content = row()
        .w_full()
        .pad_x(Space::GROUP)
        .gap_by(Space::GROUP)
        .items_center()
        .offset(fold.mark, 0.0)
        .child(mark.child(brand_mark(state, 32.0)))
        .child(rail_word(
            text("Ranki")
                .font(TextStyle::new(18.0, 700.0))
                .color(colors.text)
                .truncate()
                .help_when_truncated("Ranki"),
            "nav-wordmark",
            fold,
            fold.words,
        ));
    row().pad_b(Space::BLOCK).child(content)
}

fn add_entry(state: &AppState, fold: Fold) -> El {
    let colors = state.colors();
    let theme_kind = state.theme();
    let active = state.view == View::AddCard;
    let shades = add_shades(colors, theme_kind, active);
    let content = row()
        .w_full()
        .h_full()
        .pad_x(Space::RELATED)
        .gap_by(Space::GROUP)
        .items_center()
        .offset(fold.glyphs, 0.0)
        .child(rail_icon(
            components::icon(&icons::PLUS, 18.0, shades.ink),
            "nav-add-icon",
        ))
        .child(rail_word(
            text("Add card")
                .color(shades.ink)
                .truncate()
                .help_when_truncated("Add card"),
            "nav-add-label",
            fold,
            fold.words,
        ))
        .child(el().grow(1.0))
        .child(rail_word(
            rail_keycap(state, colors, active, Action::AddCard),
            "nav-add-keycap",
            fold,
            fold.keys,
        ));
    let mut entry = pressable(
        shades,
        row()
            .key("nav-add")
            .h(44.0)
            .w_full()
            .rounded(Rounding::Control)
            .fill(shades.fill)
            .color(shades.ink)
            .font(TextStyle::new(14.0, 600.0))
            .label("Add card")
            .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                dispatch(state, UiAction::OpenAdd, tx);
            })
            .child(content),
    );
    if fold.compact {
        entry = entry.tip("Add card");
    }
    entry
}

/// The badge a row shows for its shortcut, filled in when it opens the shown
/// screen, and empty when the shortcut is turned off.
#[expect(
    clippy::too_many_arguments,
    reason = "a badge needs the state, palette, active flag, and action"
)]
fn rail_keycap(
    state: &AppState,
    colors: theme::Palette,
    active: bool,
    action: Action,
) -> El {
    let key = keymap::hint(state, action);
    if key.is_empty() {
        return row();
    }
    components::keycap(colors, active, key)
}

fn rail_item(state: &AppState, item: RailItem, fold: Fold) -> El {
    let colors = state.colors();
    let selected = item.view == Some(state.view);
    let shades = nav_shades(colors, selected);
    let content = row()
        .w_full()
        .h_full()
        .pad_x(Space::RELATED)
        .gap_by(Space::RELATED)
        .items_center()
        .offset(fold.glyphs, 0.0)
        .child(rail_icon(
            components::icon(item.glyph, 18.0, shades.ink),
            format!("nav-icon-{}", item.label),
        ))
        .child(rail_word(
            text(item.label)
                .color(shades.ink)
                .truncate()
                .help_when_truncated(item.label),
            format!("nav-label-{}", item.label),
            fold,
            fold.words,
        ))
        .child(el().grow(1.0))
        .child(rail_word(
            rail_keycap(state, colors, false, item.shortcut),
            format!("nav-keycap-{}", item.label),
            fold,
            fold.keys,
        ));
    let mut entry = pressable(
        shades,
        row()
            .key(format!("nav-{}", item.label))
            .h(40.0)
            .w_full()
            .rounded(Rounding::Control)
            .fill(shades.fill)
            .color(shades.ink)
            .font(TextStyle::new(14.0, 600.0))
            .label(item.label)
            .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                dispatch(state, item.action.clone(), tx);
            })
            .child(content),
    );
    if fold.compact {
        entry = entry.tip(item.label);
    }
    entry
}
