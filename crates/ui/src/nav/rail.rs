//! The desktop navigation rail: its resizable width and its destinations.

use std::{cell::RefCell, collections::HashMap};

use rune::{
    Cx, Drag, El, Icon, Live, Phase, Spring, TextStyle, Tween, Tx, col, el,
    row, text,
};

use crate::{
    app::{State as AppState, UiAction, View, dispatch},
    brand::RAI,
    components::{self, pressable},
    icons, theme,
};

type ProgressCache = RefCell<HashMap<u64, Tween<[f32; 4]>>>;

/// How far a rail word travels toward its icon as the rail compacts.
const RAIL_WORD_TRAVEL: f32 = theme::SPACE_GUTTER;
const RAIL_ICON_SIZE: f32 = 18.0;

/// Offset that centres a box in a rail whose children stay left aligned.
#[expect(
    clippy::too_many_arguments,
    reason = "the rail and the two paddings set the centre together"
)]
fn center_shift(width: f32, outer: f32, inner: f32, box_size: f32) -> f32 {
    (width - 2.0 * (outer + inner) - box_size) * 0.5
}

/// Where an icon or the wordmark sits at this rail width.
fn icon_offset(width: f32) -> [f32; 2] {
    [
        center_shift(
            width,
            theme::SPACE_RELATED,
            theme::SPACE_RELATED,
            RAIL_ICON_SIZE,
        ),
        0.0,
    ]
}

fn mark_offset(width: f32) -> [f32; 2] {
    [
        center_shift(
            width,
            theme::SPACE_RELATED,
            theme::SPACE_GROUP,
            theme::BUTTON_HEIGHT + theme::SPACE_INLINE,
        ),
        0.0,
    ]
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
#[expect(
    clippy::too_many_arguments,
    reason = "the binding needs its element, key, live sources, spring, and visibility"
)]
/// Words slide toward the icon and fade with it. Live bindings retarget on
/// every width change, so a drag stays fluid even after it crosses the edge.
fn rail_word(
    mut word: El,
    key: impl Into<String>,
    nav: &State,
    spring: Spring,
    compact: bool,
) -> El {
    word = word
        .key(key)
        .live_opacity(nav.word_alpha.smooth(spring))
        .live_offset(nav.word_offset.smooth(spring));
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
    /// One countdown handle per visible toast, keyed by its sequence number.
    pub(super) progress: ProgressCache,
    icon_offset: Live<[f32; 2]>,
    mark_offset: Live<[f32; 2]>,
    word_offset: Live<[f32; 2]>,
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
            progress: RefCell::new(HashMap::new()),
            icon_offset: Live::new([0.0; 2]),
            mark_offset: Live::new([0.0; 2]),
            word_offset: Live::new([0.0; 2]),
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
            || self.width(state) < theme::NAV_COMPACT_WIDTH
    }

    /// Publishes the rail's motion targets. Live bindings spring to them on
    /// the render thread, so a drag can retarget them without a new commit.
    fn publish_motion(&self, state: &AppState) -> f32 {
        let width = theme::visible_nav_width(state.width, self.width(state));
        let compact = self.compact(state);
        if compact {
            self.icon_offset.set(icon_offset(width));
            self.mark_offset.set(mark_offset(width));
        } else {
            self.icon_offset.set([0.0; 2]);
            self.mark_offset.set([0.0; 2]);
        }
        let drift = if compact { -RAIL_WORD_TRAVEL } else { 0.0 };
        self.word_offset.set([drift, 0.0]);
        self.word_alpha.set(if compact { 0.0 } else { 1.0 });
        width
    }

    pub fn rail(&self, state: &AppState, _cx: &Cx<AppState>) -> El {
        let colors = state.colors();
        let spring = theme::spring(state.animations());
        let width = self.publish_motion(state);
        let auto_compact = state.width < theme::NAV_AUTO_COMPACT_WIDTH;
        let mut rail = col()
            .key("nav-rail")
            .w(width)
            .h_full()
            .gap(theme::SPACE_GROUP)
            .fill(colors.crust)
            .pt(theme::SPACE_SECTION)
            .px(theme::SPACE_RELATED)
            .pb(theme::SPACE_SECTION)
            .child(rail_header(state, self, spring))
            .child(add_entry(state, self, spring))
            .child(el().h(theme::SPACE_RELATED));

        for item in NAV_ITEMS {
            rail = rail.child(rail_item(state, item, self, spring));
        }

        rail = rail.child(el().grow(1.0).min_h(0.0)).child(rail_item(
            state,
            RailItem {
                label: "Settings",
                glyph: &icons::SETTINGS,
                key: ",",
                view: View::Settings,
                action: UiAction::OpenSettings,
            },
            self,
            spring,
        ));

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
    key: &'static str,
    view: View,
    action: UiAction,
}

const NAV_ITEMS: [RailItem; 5] = [
    RailItem {
        label: "Decks",
        glyph: &icons::GRID,
        key: "D",
        view: View::Decks,
        action: UiAction::OpenDecks,
    },
    RailItem {
        label: "Browse",
        glyph: &icons::BOOK,
        key: "B",
        view: View::Browse,
        action: UiAction::OpenBrowse,
    },
    RailItem {
        label: "Statistics",
        glyph: &icons::CHART,
        key: "T",
        view: View::Statistics,
        action: UiAction::OpenStatistics,
    },
    RailItem {
        label: "Note types",
        glyph: &icons::DECK_LAYERS,
        key: "N",
        view: View::NoteTypes,
        action: UiAction::OpenNoteTypes,
    },
    RailItem {
        label: "Tags",
        glyph: &icons::TAG_THIN,
        key: "G",
        view: View::Tags,
        action: UiAction::OpenTags,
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
    let mark_size = theme::BUTTON_HEIGHT + theme::SPACE_INLINE;
    let mut mark = row()
        .w(mark_size)
        .h(mark_size)
        .mb(theme::SPACE_INLINE)
        .items_center()
        .justify_center()
        .key("nav-mark")
        .live_offset(nav.mark_offset.smooth(spring));
    if compact {
        mark = mark.help("Ranki");
    }
    row()
        .px(theme::SPACE_GROUP)
        .pb(theme::SPACE_BLOCK)
        .gap(theme::SPACE_GROUP)
        .items_center()
        .child(mark.child(brand_mark(state, 32.0)))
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
            .px(theme::SPACE_RELATED)
            .gap(theme::SPACE_GROUP)
            .items_center()
            .radius(12.0)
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
    if compact {
        entry = entry.help("Add card");
    }
    entry
        .child(rail_word(
            text("Add card").color(shades.ink),
            "nav-add-label",
            nav,
            spring,
            compact,
        ))
        .child(el().grow(1.0))
        .child(rail_word(
            components::keycap(colors, active, "A"),
            "nav-add-keycap",
            nav,
            spring,
            compact,
        ))
}

#[expect(
    clippy::too_many_arguments,
    reason = "the row needs its state, item, nav bindings, and motion"
)]
fn rail_item(
    state: &AppState,
    item: RailItem,
    nav: &State,
    spring: Spring,
) -> El {
    let colors = state.colors();
    let compact = nav.compact(state);
    let selected = state.view == item.view;
    let shades = nav_shades(colors, selected);
    let mut entry = pressable(
        shades,
        row()
            .key(format!("nav-{}", item.label))
            .h(40.0)
            .w_full()
            .px(theme::SPACE_RELATED)
            .gap(theme::SPACE_RELATED)
            .items_center()
            .radius(10.0)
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
    if compact {
        entry = entry.help(item.label);
    }
    entry
        .child(rail_word(
            text(item.label).color(shades.ink),
            format!("nav-label-{}", item.label),
            nav,
            spring,
            compact,
        ))
        .child(el().grow(1.0))
        .child(rail_word(
            components::keycap(colors, false, item.key),
            format!("nav-keycap-{}", item.label),
            nav,
            spring,
            compact,
        ))
}
