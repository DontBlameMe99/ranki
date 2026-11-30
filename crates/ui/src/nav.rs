//! Navigation rail, phone tab bar, toasts, and the help sheet.

use std::{cell::RefCell, collections::HashMap, time::Duration};

use ranki_model::Rating;
use rune::{
    Cx, Drag, El, Icon, Live, Phase, ScrollSpec, Spring, TextStyle, Transition,
    Tween, Tx, col, el, row, text,
};
use rune_kit::{Dialog, ScrollBar, ScrollBarStyle};

use crate::{
    app::{
        Confirmation, State as AppState, TOAST_LIFETIME, Toast, ToastKind,
        UiAction, View, dispatch, display_answer_key,
    },
    brand::RAI,
    browse,
    components::{self, ButtonTone, pressable},
    decks, icons, theme,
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
fn nav_shades(colors: theme::Palette, selected: bool) -> components::Shades {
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
    reason = "an icon control needs its key, glyph, size, ink, and hover color"
)]
/// A small icon-only control. Callers supply its label, help, and handler.
fn icon_button(
    key: impl Into<String>,
    glyph: &'static Icon,
    target: f32,
    glyph_size: f32,
    ink: rune::Color,
    hover: rune::Color,
) -> El {
    el().key(key)
        .w(target)
        .h(target)
        .items_center()
        .justify_center()
        .radius(6.0)
        .hover_fill(hover)
        .cursor(rune::Cursor::Pointer)
        .child(components::icon(glyph, glyph_size, ink))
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
pub struct State {
    pub width: Option<f32>,
    pub dragging: bool,
    expanded_width: Option<f32>,
    /// Pointer position while it rests on the resize divider, for a tooltip
    /// anchored under the cursor instead of the divider's full height.
    pub divider_tip: Option<[f32; 2]>,
    /// One countdown handle per visible toast, keyed by its sequence number.
    progress: ProgressCache,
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
    fn compact(&self, state: &AppState) -> bool {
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
        let spring = theme::SPRING;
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

    #[expect(
        clippy::unused_self,
        reason = "the nav module contract owns this method"
    )]
    pub fn bottom_bar(&self, state: &AppState, _cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let mut bar = row()
            .key("mobile-nav")
            .w_full()
            .h(theme::MOBILE_NAV_HEIGHT)
            .items_center()
            .gap(theme::SPACE_INLINE)
            .px(theme::SPACE_INLINE)
            .fill(colors.crust)
            .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface0);
        for item in TABS {
            bar = bar.child(tab(state, item));
        }
        bar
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

const NAV_ITEMS: [RailItem; 3] = [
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
];

struct TabItem {
    label: &'static str,
    glyph: &'static Icon,
    view: View,
    action: UiAction,
}

const TABS: [TabItem; 5] = [
    TabItem {
        label: "Decks",
        glyph: &icons::GRID,
        view: View::Decks,
        action: UiAction::OpenDecks,
    },
    TabItem {
        label: "Browse",
        glyph: &icons::BOOK,
        view: View::Browse,
        action: UiAction::OpenBrowse,
    },
    TabItem {
        label: "Add",
        glyph: &icons::PLUS,
        view: View::AddCard,
        action: UiAction::OpenAdd,
    },
    TabItem {
        label: "Statistics",
        glyph: &icons::CHART,
        view: View::Statistics,
        action: UiAction::OpenStatistics,
    },
    TabItem {
        label: "Settings",
        glyph: &icons::SETTINGS,
        view: View::Settings,
        action: UiAction::OpenSettings,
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

fn tab(state: &AppState, item: TabItem) -> El {
    let colors = state.colors();
    let selected = state.view == item.view;
    let shades = nav_shades(colors, selected);
    pressable(
        shades,
        col()
            .key(format!("bottom-nav-{}", item.label))
            .grow(1.0)
            .min_w(theme::MOBILE_TOUCH_TARGET)
            .h(theme::MOBILE_TOUCH_TARGET)
            .gap(theme::SPACE_INLINE)
            .items_center()
            .justify_center()
            .radius(10.0)
            .fill(shades.fill)
            .color(shades.ink)
            .font(TextStyle::new(10.0, 600.0))
            .label(item.label)
            .on_press_tx(move |state: &mut AppState, tx: &mut Tx| {
                dispatch(state, item.action.clone(), tx);
            })
            .child(components::icon(item.glyph, 20.0, shades.ink))
            .child(text(item.label).color(shades.ink)),
    )
}

/// Dialogs and sheets owned by the shell.
pub fn overlays(state: &AppState, cx: &Cx<AppState>, layer: &mut Vec<El>) {
    divider_tooltip(state, layer);
    confirmation_dialog(state, layer);
    help_dialog(state, cx, layer);
}
fn divider_tooltip(state: &AppState, layer: &mut Vec<El>) {
    let Some([x, y]) = state.nav.divider_tip else {
        return;
    };
    let action = if state.nav.compact(state) {
        "Click to expand"
    } else {
        "Click to collapse"
    };
    layer.push(
        el().key("nav-divider-tip")
            // Rounding a one-point anchor can move it off the pointer.
            .absolute(x - 1.0, y - 1.0)
            .w(2.0)
            .h(2.0)
            .motion(rune::Spring::NONE)
            .help("Drag to resize")
            .help_row(action),
    );
}

fn confirmation_dialog(state: &AppState, layer: &mut Vec<El>) {
    let Some(confirmation) = &state.confirmation else {
        return;
    };
    let (title, detail, accept, tone) = match confirmation {
        Confirmation::RemoveCard { front, .. } => (
            "Remove card?",
            format!("{front} will be deleted with its review history."),
            "Remove card",
            ButtonTone::Danger,
        ),
        Confirmation::RemoveDeck { name, .. } => (
            "Remove deck?",
            format!("{name} and every card below it will be deleted."),
            "Remove deck",
            ButtonTone::Danger,
        ),
        Confirmation::Reload => (
            "Reload collection?",
            String::from(
                "This ends the current review session and loads the latest collection.",
            ),
            "Reload",
            ButtonTone::Primary,
        ),
    };

    let colors = state.colors();
    let kit = state.kit();
    let style = theme::Style::new(colors, state.theme());
    let cancel = components::dialog_button(
        style,
        ButtonTone::Neutral,
        "confirm-cancel",
        "Cancel",
        Some("Esc"),
    )
    .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
        dispatch(state, UiAction::CancelDialog, tx);
    });
    let accept_button = components::dialog_button(
        style,
        tone,
        "confirm-primary",
        accept,
        Some("Enter"),
    )
    .autofocus()
    .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
        dispatch(state, UiAction::Confirm, tx);
    });
    let actions = row()
        .gap(theme::SPACE_GROUP)
        .justify_end()
        .child(cancel)
        .child(accept_button);
    Dialog::new("confirm", title)
        .description(detail)
        .width((state.width - 32.0).clamp(0.0, 420.0))
        .fit()
        .open(true)
        .click_outside(false)
        .on_close(|app: &mut AppState| {
            app.confirmation = None;
        })
        .child(actions)
        .build(&kit, layer);
}

#[expect(
    clippy::too_many_lines,
    reason = "the help sheet owns its rows, buttons, and root height"
)]
fn help_dialog(state: &AppState, cx: &Cx<AppState>, layer: &mut Vec<El>) {
    if !state.help_open {
        return;
    }
    let colors = state.colors();
    let kit = state.kit();
    let style = theme::Style::new(colors, state.theme());
    let mobile = theme::is_mobile_width(state.width);
    let reserved = if mobile {
        theme::MOBILE_NAV_HEIGHT
    } else {
        0.0
    };
    let viewport = cx.layout("root").map_or(state.height, |rect| rect[3]);
    let height = (viewport - 32.0 - reserved).clamp(0.0, 520.0);
    let rows = col()
        .key("help-rows")
        .grow(1.0)
        .min_h(0.0)
        .gap(theme::SPACE_GROUP)
        .scroll(ScrollSpec::default())
        .children(help_rows_el(help_rows(state), colors))
        .scroll_bar_styled(ScrollBarStyle::from_kit(&kit));
    let close = components::dialog_button(
        style,
        ButtonTone::Neutral,
        "help-close",
        "Close",
        None,
    )
    .autofocus()
    .on_press_tx(|app: &mut AppState, tx: &mut Tx| {
        dispatch(app, UiAction::CancelDialog, tx);
    });
    let dismiss = icon_button(
        "help-dismiss",
        &icons::X,
        24.0,
        16.0,
        colors.subtext,
        colors.surface0,
    )
    .label("Close")
    .help("Close")
    .on_press_tx(|app: &mut AppState, tx: &mut Tx| {
        dispatch(app, UiAction::CancelDialog, tx);
    });
    let mut panel = col()
        .key("help-modal")
        .role("dialog")
        .label("Keyboard")
        .w((state.width - 32.0).clamp(0.0, 560.0))
        .h(height)
        .gap(theme::SPACE_GROUP)
        .padding(theme::SPACE_SECTION)
        .radius(18.0)
        .fill(colors.mantle)
        .border(1.0, colors.surface0)
        .modal(false, |app: &mut AppState| app.help_open = false)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    text("Keyboard")
                        .font(TextStyle::new(14.0, 700.0))
                        .color(colors.text),
                )
                .child(dismiss),
        )
        .child(rows)
        .child(row().justify_end().child(close));
    if mobile {
        panel = panel.mb(theme::MOBILE_NAV_HEIGHT);
    }

    let scrim = components::modal_scrim("help-scrim", colors).on_press_tx(
        |app: &mut AppState, _tx: &mut Tx| {
            app.help_open = false;
        },
    );
    layer.push(components::modal_layer("help-layer", scrim, panel));
}

const HELP_ROWS: [(&str, &str); 16] = [
    ("Space", "Reveal / Good"),
    ("1 - 4", "Grade card"),
    ("Ctrl Z", "Undo last grade"),
    ("R", "Flip card"),
    ("S", "Study again"),
    ("Esc", "End session"),
    ("B", "Browse"),
    (",", "Settings"),
    ("N", "Next deck"),
    ("F5", "Reload collection"),
    ("A / D", "Add card / Decks"),
    ("T", "Statistics"),
    ("Ctrl/Cmd Enter", "Save note"),
    ("Tab", "Next control"),
    ("Shift Tab", "Previous control"),
    ("?", "This sheet"),
];

/// The help sheet rows, with the grade row naming the configured answer keys.
fn help_rows(state: &AppState) -> Vec<(String, &'static str)> {
    let grade = [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy]
        .into_iter()
        .map(|rating| {
            display_answer_key(state.options.study.answer_key(rating))
        })
        .filter(|key| !key.is_empty())
        .collect::<Vec<_>>()
        .join(" / ");
    HELP_ROWS
        .iter()
        .map(|&(key, label)| {
            let shown = if label == "Grade card" && !grade.is_empty() {
                grade.clone()
            } else {
                key.to_owned()
            };
            (shown, label)
        })
        .collect()
}

/// Lays the rows out with a key column wide enough for the longest key.
fn help_rows_el(
    rows: Vec<(String, &'static str)>,
    colors: theme::Palette,
) -> Vec<El> {
    let longest = rows
        .iter()
        .map(|(key, _)| key.chars().count())
        .max()
        .unwrap_or(0);
    let key_width =
        (f32::from(u16::try_from(longest).unwrap_or(u16::MAX)) * 7.0 + 20.0)
            .clamp(120.0, 260.0);
    rows.into_iter()
        .map(|(key, label)| help_row(key, label, colors, key_width))
        .collect()
}

#[expect(
    clippy::too_many_arguments,
    reason = "a row is its key, its description, the palette and the column width"
)]
fn help_row(
    key: String,
    label: &'static str,
    colors: theme::Palette,
    key_width: f32,
) -> El {
    row()
        .w_full()
        .gap(theme::SPACE_GROUP)
        .items_center()
        .child(
            col()
                .w(key_width)
                .shrink()
                .min_w(0.0)
                .items_start()
                .child(components::keycap(colors, false, key)),
        )
        .child(
            text(label)
                .font(TextStyle::new(12.0, 400.0))
                .color(colors.subtext),
        )
}

static WARNING: Icon = Icon {
    name: "icon-warning",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10.3 3.8 2.6 17a2 2 0 0 0 1.7 3h15.4a2 2 0 0 0 1.7-3L13.7 3.8a2 2 0 0 0-3.4 0z"/><path d="M12 9v4"/><path d="M12 17h.01"/></g>"#,
};

static ERROR: Icon = Icon {
    name: "icon-error",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M9 9l6 6M15 9l-6 6"/></g>"#,
};

#[expect(
    clippy::needless_pass_by_ref_mut,
    reason = "the overlay contract passes a mutable context to every overlay"
)]
pub fn toasts(state: &AppState, cx: &mut Cx<AppState>) -> El {
    let reduce_motion = state
        .options
        .reduce_motion
        .unwrap_or_else(|| cx.system_reduced_motion());
    let spring = theme::SPRING;
    let layout = ToastLayout::new(state);
    let cards = state.toasts.iter().enumerate().map(|(index, toast)| {
        toast_card(state, toast, index, &layout, reduce_motion, spring)
    });
    el().key("toast-stack")
        .pin(None, None, Some(16.0), Some(layout.bottom))
        .w(layout.width)
        .h(layout.height)
        .motion(theme::SPRING)
        .on_hover_change(|state: &mut AppState, inside, _tx: &mut Tx| {
            state.toast_stack_expanded = inside;
        })
        .children(cards)
}

/// Measured positions of the collapsed or expanded cards.
struct ToastLayout {
    width: f32,
    bottom: f32,
    height: f32,
    offsets: Vec<f32>,
    widths: Vec<f32>,
}

impl ToastLayout {
    #[expect(
        clippy::excessive_nesting,
        reason = "collapsed and expanded offsets are decided in one stack pass"
    )]
    fn new(state: &AppState) -> Self {
        let width = (state.width - 32.0).clamp(0.0, 320.0);
        let bottom = if theme::is_mobile_width(state.width) {
            theme::MOBILE_NAV_HEIGHT + 16.0
        } else {
            16.0
        };
        let count = state.toasts.len();
        let heights: Vec<f32> = state
            .toasts
            .iter()
            .map(|toast| toast_height(&toast.text, width))
            .collect();
        let mut offsets = vec![0.0; count];
        let mut used_height = 0.0;
        for depth in 1..count {
            let card_height = heights
                .get(count.saturating_sub(depth))
                .copied()
                .unwrap_or(0.0);
            used_height += card_height;
            let index = count.saturating_sub(depth.saturating_add(1));
            let next = index.saturating_add(1);
            let offset = if state.toast_stack_expanded {
                used_height
                    + 12.0 * f32::from(u16::try_from(depth).unwrap_or(u16::MAX))
            } else {
                let front_bottom = offsets.get(next).copied().unwrap_or(0.0)
                    + heights.get(next).copied().unwrap_or(0.0);
                let peek = (front_bottom + 12.0 - card_height).max(0.0);
                (used_height * 0.2).max(peek)
            };
            if let Some(slot) = offsets.get_mut(index) {
                *slot = offset;
            }
        }
        let width_of = |index: usize| {
            let depth = count.saturating_sub(index.saturating_add(1));
            (width - 6.0 * f32::from(u16::try_from(depth).unwrap_or(u16::MAX)))
                .max(0.0)
        };
        let widths = (0..count).map(width_of).collect();
        let height = offsets
            .iter()
            .zip(heights.iter())
            .map(|(offset, card_height)| offset + card_height)
            .fold(0.0, f32::max);
        Self {
            width,
            bottom,
            height,
            offsets,
            widths,
        }
    }
}

/// Draws one card, with its tone icon, message, dismiss button, and countdown.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "a card needs state, its toast, its index, the stack layout, and motion"
)]
fn toast_card(
    state: &AppState,
    toast: &Toast,
    index: usize,
    layout: &ToastLayout,
    reduce_motion: bool,
    spring: rune::Spring,
) -> El {
    let colors = state.colors();
    let (hue, glyph) = match toast.kind {
        ToastKind::Success => (colors.green, &icons::CHECK),
        ToastKind::Warning => (colors.peach, &WARNING),
        ToastKind::Error => (colors.red, &ERROR),
    };
    let seq = toast.seq;
    let width = layout.widths.get(index).copied().unwrap_or(0.0);
    let offset = layout.offsets.get(index).copied().unwrap_or(0.0);
    let height = toast_height(&toast.text, layout.width);
    let progress_width = (width - 22.0).max(0.0);
    let (bar_width, tween) = if reduce_motion {
        let left =
            ((toast.expires - state.clock) / TOAST_LIFETIME).clamp(0.0, 1.0);
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the remaining fraction is clamped to 0..=1"
        )]
        let fraction = left as f32;
        (progress_width * fraction, None)
    } else {
        (
            progress_width,
            Some(progress_tween(state, seq, progress_width)),
        )
    };
    let dismiss = icon_button(
        format!("toast-dismiss-{seq}"),
        &icons::X,
        22.0,
        14.0,
        colors.subtext,
        colors.surface1,
    )
    .press_fill(theme::alpha(colors.text, 0.08))
    .role("button")
    .label("Dismiss toast")
    .help("Dismiss")
    .on_press_tx(move |state: &mut AppState, _tx: &mut Tx| {
        state.clear_toast_if(Some(seq));
    });
    let body = col()
        .key(format!("toast-card-{seq}"))
        .w(width)
        .h(height)
        .radius(10.0)
        .fill(colors.surface0)
        .border(1.0, colors.surface1)
        .clip_rounded(10.0)
        .motion(spring)
        .transition(if reduce_motion {
            Transition::none()
        } else {
            Transition::offset(0.0, 12.0).combined(Transition::opacity())
        })
        .transition_motion(spring, spring)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .items_center()
                .gap(10.0)
                .px(14.0)
                .py(12.0)
                .child(components::icon(glyph, 20.0, hue))
                .child(
                    text(toast.text.clone())
                        .font(TextStyle::new(13.0, 400.0).lh(18.0))
                        .color(colors.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(dismiss),
        )
        .child(toast_progress(
            seq,
            progress_width,
            bar_width,
            hue,
            tween.as_ref(),
        ));
    let card_wrapper = el()
        .key(format!("toast-{seq}"))
        .pin(None, None, Some(0.0), Some(offset))
        .w(width);
    let settled_wrapper = if reduce_motion {
        card_wrapper.instant_changes()
    } else {
        card_wrapper
    };
    settled_wrapper
        .transition(if reduce_motion {
            Transition::none()
        } else {
            Transition::opacity()
        })
        .transition_motion(spring, spring)
        .child(body)
}

/// The dim track and the tone-colored countdown that drains over its lifetime.
#[expect(
    clippy::too_many_arguments,
    reason = "the bar needs its identity, track, fill, tone, and countdown"
)]
fn toast_progress(
    seq: u64,
    track_width: f32,
    bar_width: f32,
    hue: rune::Color,
    tween: Option<&Tween<[f32; 4]>>,
) -> El {
    let fill = el()
        .key(format!("toast-progress-{seq}"))
        .size(bar_width, 3.0)
        .fill(hue);
    let presented_fill = if let Some(live) = tween {
        fill.live_rect(live)
    } else {
        fill
    };
    el().w(track_width)
        .h(3.0)
        .mx(11.0)
        .radius(3.0)
        .fill(theme::alpha(hue, 0.18))
        .clip_rounded(3.0)
        .child(presented_fill)
}

/// Keeps one countdown per visible message so the bar does not restart when
/// the stack expands or another message arrives.
fn progress_tween(state: &AppState, seq: u64, width: f32) -> Tween<[f32; 4]> {
    let mut cache = state.nav.progress.borrow_mut();
    cache.retain(|active, _| {
        state.toasts.iter().any(|toast| toast.seq == *active)
    });
    cache
        .entry(seq)
        .or_insert_with(|| {
            Tween::linear(
                [0.0, 0.0, width, 3.0],
                [0.0, 0.0, 0.0, 3.0],
                Duration::from_secs_f64(TOAST_LIFETIME),
            )
        })
        .clone()
}

/// Estimated card height from wrapped message text. The icon, close button,
/// and padding leave about 230 points for text at the default width.
fn toast_height(text: &str, width: f32) -> f32 {
    let text_width = (width - 90.0).max(1.0);
    let per_line = if text_width >= 220.0 {
        40
    } else if text_width >= 160.0 {
        30
    } else {
        20
    };
    let lines = text.chars().count().div_ceil(per_line);
    let total = lines.saturating_mul(18).saturating_add(24);
    let pixels = f32::from(u16::try_from(total).unwrap_or(u16::MAX));
    pixels.max(64.0)
}

/// Runs the action a confirmation dialog accepted.
pub fn confirm(state: &mut AppState, tx: &mut Tx) {
    let Some(confirmation) = state.confirmation.take() else {
        return;
    };
    match confirmation {
        Confirmation::RemoveDeck { id, .. } => {
            decks::remove_deck(state, id, tx);
        }
        Confirmation::RemoveCard { id, .. } => {
            browse::remove_card(state, id, tx);
        }
        Confirmation::Reload => state.reload_collection(),
    }
}
