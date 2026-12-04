//! The desktop navigation rail: its resizable width and its destinations.

use crate::components::Tip;
use crate::theme::Pad;
use crate::theme::Space;
use std::{cell::RefCell, collections::HashMap};

use ranki_motion::{animations, land};
use rune::{
    Cx, Drag, El, Icon, Live, Phase, ScrollSpec, Spring, TextEdit, TextStyle,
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
    theme::{self, Bordered, Rounding},
};

type ProgressCache = RefCell<HashMap<u64, Tween<[f32; 4]>>>;

const RAIL_ICON_SIZE: f32 = 18.0;

/// Offset that centres a box in a rail whose children stay left aligned.
#[expect(
    clippy::too_many_arguments,
    reason = "the rail and the two paddings set the centre together"
)]
const fn center_shift(
    width: f32,
    outer: f32,
    inner: f32,
    box_size: f32,
) -> f32 {
    (width - 2.0 * (outer + inner) - box_size) * 0.5
}

/// How far the icon column tightens into the collapsed rail. The rail narrows
/// around the column, so this is a nudge, not a slide across the words.
const RAIL_ICON_OFFSET: f32 = center_shift(
    theme::NAV_WIDTH_MIN,
    Space::RELATED.px(),
    Space::RELATED.px(),
    RAIL_ICON_SIZE,
);

/// The same nudge for the wordmark, whose header carries less padding.
const RAIL_MARK_OFFSET: f32 = center_shift(
    theme::NAV_WIDTH_MIN,
    Space::RELATED.px(),
    Space::GROUP.px(),
    theme::BUTTON_HEIGHT + Space::INLINE.px(),
);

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
#[expect(
    clippy::too_many_arguments,
    reason = "the binding needs its element, key, live source, spring, and visibility"
)]
/// Words fade out where they sit as the rail narrows, so they never cross the
/// icons. Live bindings retarget on every width change, so a drag stays fluid
/// even after it crosses the edge.
fn rail_word(
    mut word: El,
    key: impl Into<String>,
    nav: &State,
    spring: Spring,
    compact: bool,
) -> El {
    word = word.key(key).live_opacity(nav.word_alpha.smooth(spring));
    if compact {
        word.a11y_hidden().inert()
    } else {
        word
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the binding needs its element, key, live source, and spring"
)]
fn rail_icon(
    icon: El,
    key: impl Into<String>,
    nav: &State,
    spring: Spring,
) -> El {
    icon.key(key).live_offset(nav.icon_offset.smooth(spring))
}

/// Width of the rail in points, remembered between runs.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the drag flag and the More sheet are independent"
)]
pub struct State {
    pub width: Option<f32>,
    pub dragging: bool,
    expanded_width: Option<f32>,
    /// Pointer position while it rests on the resize divider, for a tooltip
    /// anchored under the cursor instead of the divider's full height.
    pub divider_tip: Option<[f32; 2]>,
    /// Whether the phone's More sheet is up.
    pub more_open: bool,
    /// The shortcut row listening for its new key.
    pub help_capture: Option<Capture>,
    /// The sequence a touch device types into a listening row.
    pub help_draft: TextEdit,
    /// When the last refused key arrived, so its nudge can return.
    pub help_refused_at: Option<f64>,
    /// One countdown handle per visible toast, keyed by its sequence number.
    pub(super) progress: ProgressCache,
    icon_offset: Live<[f32; 2]>,
    mark_offset: Live<[f32; 2]>,
    word_alpha: Live<f32>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            width: None,
            dragging: false,
            expanded_width: None,
            divider_tip: None,
            more_open: false,
            help_capture: None,
            help_draft: TextEdit::new(String::new()),
            help_refused_at: None,
            progress: RefCell::new(HashMap::new()),
            icon_offset: Live::new([0.0; 2]),
            mark_offset: Live::new([0.0; 2]),
            word_alpha: Live::new(1.0),
        }
    }
}

impl State {
    pub(crate) const fn expanded_width(&self) -> Option<f32> {
        self.expanded_width
    }

    pub(crate) const fn set_expanded_width(&mut self, width: Option<f32>) {
        self.expanded_width = width;
    }

    #[must_use]
    fn width(&self, state: &AppState) -> f32 {
        theme::nav_width(
            self.width
                .or(state.options.ui_state.nav_width)
                .unwrap_or(theme::NAV_WIDTH),
        )
    }

    #[must_use]
    pub(super) fn compact(&self, state: &AppState) -> bool {
        state.width < theme::NAV_AUTO_COMPACT_WIDTH
            || self.width(state) <= theme::NAV_COMPACT_WIDTH
    }

    /// Publishes the rail's motion targets. Live bindings spring to them on
    /// the render thread, so a drag can retarget them without a new commit.
    /// The words and the glyph column share one driver, so they stay in step.
    fn publish_motion(&self, state: &AppState) -> f32 {
        let width = theme::visible_nav_width(state.width, self.width(state));
        let words = theme::nav_word_alpha(width);
        let collapsed = 1.0 - words;
        self.word_alpha.set(words);
        self.icon_offset.set([RAIL_ICON_OFFSET * collapsed, 0.0]);
        self.mark_offset.set([RAIL_MARK_OFFSET * collapsed, 0.0]);
        width
    }

    pub fn rail(&self, state: &AppState, _cx: &Cx<AppState>) -> El {
        let colors = state.colors();
        let spring = land(animations().settle, state.animations());
        let width = self.publish_motion(state);
        let auto_compact = state.width < theme::NAV_AUTO_COMPACT_WIDTH;
        let mut rows = col()
            .key("nav-rows")
            .w_full()
            .gap_by(Space::GROUP)
            .child(rail_header(state, self, spring))
            .child(add_entry(state, self, spring))
            .child(el().h(Space::RELATED.px()));

        for item in NAV_ITEMS {
            rows = rows.child(rail_item(state, item, self, spring));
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
            .child(
                rows.grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec::default())
                    .scroll_bar_styled(ScrollBarStyle::from_kit(&state.kit())),
            )
            .child(rail_item(state, SHORTCUTS, self, spring))
            .child(rail_item(state, SETTINGS, self, spring));
        if auto_compact {
            rail
        } else {
            rail.child(self.divider(state, colors))
        }
    }

    fn divider(&self, state: &AppState, colors: theme::Palette) -> El {
        let label = if self.width(state) > theme::NAV_WIDTH_MIN {
            "Collapse navigation"
        } else {
            "Expand navigation"
        };
        el().key("nav-divider")
            .pin(None, Some(0.0), Some(0.0), None)
            .w(theme::NAV_DIVIDER_WIDTH)
            .h_full()
            .fill(if self.dragging {
                colors.mauve
            } else {
                theme::alpha(colors.text, 0.0)
            })
            .hover_fill(theme::alpha(colors.mauve, 0.6))
            .cursor(rune::Cursor::ResizeColumn)
            .role("button")
            .label(label)
            .on_press(toggle_nav)
            .on_pointer_move(|state: &mut AppState, point| {
                state.nav.divider_tip = Some([point.x, point.y]);
            })
            .on_hover_change(|state: &mut AppState, inside, _tx| {
                state.nav.divider_tip =
                    inside.then_some(state.nav.divider_tip).flatten();
            })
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

const fn set_nav_width(state: &mut AppState, requested: f32) {
    let width = theme::nav_width(requested);
    state.nav.width = Some(width);
    state.options.ui_state.nav_width = Some(width);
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
    if current > theme::NAV_WIDTH_MIN {
        state.nav.expanded_width = Some(current);
        set_nav_width(state, theme::NAV_WIDTH_MIN);
    } else {
        let expanded = state.nav.expanded_width.unwrap_or(theme::NAV_WIDTH);
        set_nav_width(state, expanded);
    }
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

fn rail_header(state: &AppState, nav: &State, spring: Spring) -> El {
    let colors = state.colors();
    let compact = nav.compact(state);
    let mark_size = theme::BUTTON_HEIGHT + Space::INLINE.px();
    let mut mark = row()
        .w(mark_size)
        .h(mark_size)
        .margin_b(Space::INLINE)
        .items_center()
        .justify_center()
        .key("nav-mark")
        .live_offset(nav.mark_offset.smooth(spring));
    mark = mark.child(brand_mark(state, 32.0));
    if compact {
        mark = mark.tip("Ranki");
    }
    row()
        .pad_x(Space::GROUP)
        .pad_b(Space::BLOCK)
        .gap_by(Space::GROUP)
        .items_center()
        .child(mark)
        .child(rail_word(
            text("Ranki")
                .font(TextStyle::new(18.0, 700.0))
                .color(colors.text),
            "nav-wordmark",
            nav,
            spring,
            compact,
        ))
}

fn add_entry(state: &AppState, nav: &State, spring: Spring) -> El {
    let colors = state.colors();
    let compact = nav.compact(state);
    let theme_kind = state.theme();
    let active = state.view == View::AddCard;
    let shades = add_shades(colors, theme_kind, active);
    let mut entry = pressable(
        shades,
        row()
            .key("nav-add")
            .h(44.0)
            .w_full()
            .pad_x(Space::RELATED)
            .gap_by(Space::GROUP)
            .items_center()
            .rounded(Rounding::Control)
            .fill(shades.fill)
            .color(shades.ink)
            .font(TextStyle::new(14.0, 600.0))
            .label("Add card")
            .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
                dispatch(state, UiAction::OpenAdd, tx);
            })
            .child(rail_icon(
                components::icon(&icons::PLUS, 18.0, shades.ink),
                "nav-add-icon",
                nav,
                spring,
            )),
    );
    entry = entry
        .child(rail_word(
            text("Add card").color(shades.ink),
            "nav-add-label",
            nav,
            spring,
            compact,
        ))
        .child(el().grow(1.0))
        .child(rail_word(
            rail_keycap(state, colors, active, Action::AddCard),
            "nav-add-keycap",
            nav,
            spring,
            compact,
        ));
    if compact {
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

#[expect(
    clippy::too_many_arguments,
    reason = "a rail row carries the state, its item, the rail motion, and its spring"
)]
fn rail_item(
    state: &AppState,
    item: RailItem,
    nav: &State,
    spring: Spring,
) -> El {
    let colors = state.colors();
    let compact = nav.compact(state);
    let selected = item.view == Some(state.view);
    let shades = nav_shades(colors, selected);
    let mut entry = pressable(
        shades,
        row()
            .key(format!("nav-{}", item.label))
            .h(40.0)
            .w_full()
            .pad_x(Space::RELATED)
            .gap_by(Space::RELATED)
            .items_center()
            .rounded(Rounding::Control)
            .fill(shades.fill)
            .color(shades.ink)
            .font(TextStyle::new(14.0, 600.0))
            .label(item.label)
            .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                dispatch(state, item.action.clone(), tx);
            })
            .child(rail_icon(
                components::icon(item.glyph, 18.0, shades.ink),
                format!("nav-icon-{}", item.label),
                nav,
                spring,
            )),
    );
    entry = entry
        .child(rail_word(
            text(item.label).color(shades.ink),
            format!("nav-label-{}", item.label),
            nav,
            spring,
            compact,
        ))
        .child(el().grow(1.0))
        .child(rail_word(
            rail_keycap(state, colors, false, item.shortcut),
            format!("nav-keycap-{}", item.label),
            nav,
            spring,
            compact,
        ));
    if compact {
        entry = entry.tip(item.label);
    }
    entry
}
